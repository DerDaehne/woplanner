// Rekta mit HTMX verbinden. Seitenlogik steht bei der Seite.
Rekta.start({ locale: 'de', strings: RektaStrings.de });

const bar = document.getElementById('bar');
if (bar) Rekta.appbar(bar);
const toasts = Rekta.toaster(document.getElementById('toasts'));

// Jeder Ort ist eine eigene Seite: sie geht zur Seite weg, die nächste kommt von
// drüben herein (Ende von base.html). Zurück und Orte weiter links laufen andersherum.
const place = document.querySelector('main.rk-place');
let stay = 0;
document.addEventListener('click', async (e) => {
  const link = e.target.closest('a[href^="/"]');
  if (!link || e.defaultPrevented || e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
  if (link.hasAttribute('download') || link.target || link.href === location.href) return;
  e.preventDefault();
  const tabs = [...document.querySelectorAll('.rk-ab-places > a')];
  const here = tabs.findIndex((a) => a.hasAttribute('aria-current')), there = tabs.findIndex((a) => a.pathname === link.pathname);
  const back = link.matches('.rk-ab-back') || (there >= 0 && there < here);
  sessionStorage.setItem('way', back ? 'back' : 'on');
  await Rekta.turn.leave(place, { back, pressed: place.contains(link) ? link : null });
  location.assign(link.href);
  // Kommt die nächste Seite nicht, etwa im Funkloch, steht diese wieder da.
  clearTimeout(stay);
  stay = setTimeout(() => Rekta.turn.enter(place, { back: !back, arriving: false }), 3000);
});
addEventListener('pagehide', () => clearTimeout(stay));
addEventListener('pageshow', (e) => { if (e.persisted) { Rekta.turn.finish(); place.hidden = false; sessionStorage.removeItem('way'); } });

// Knöpfe mit data-open öffnen ihr Blatt.
document.addEventListener('click', (e) => {
  const opener = e.target.closest('[data-open]');
  if (!opener) return;
  const dialog = document.getElementById(opener.dataset.open);
  Rekta.sheet(dialog, { dirty: () => changed(dialog.querySelector('form:not([method=dialog])')) });
  dialog.showModal();
});

// Steht etwas anderes im Formular als beim Laden?
function changed(form) {
  return [...form.elements].some((field) => {
    if (field.hidden || field.type === 'hidden') return false;
    if (field.type === 'radio' || field.type === 'checkbox') return field.checked !== field.defaultChecked;
    if (field.options) {
      const start = [...field.options].findIndex((option) => option.defaultSelected);
      return field.selectedIndex !== Math.max(start, 0);
    }
    return 'defaultValue' in field && field.value !== field.defaultValue;
  });
}

// Solange eine Anfrage läuft, nimmt der Knopf keinen zweiten Druck an. Führt die
// Antwort auf eine andere Seite, bleibt er gesperrt, bis sie da ist: gespeichert
// ist dann schon, ein zweiter Druck trüge doppelt ein.
document.addEventListener('htmx:beforeRequest', (e) => {
  const { elt, xhr, requestConfig } = e.detail;
  const button = elt.matches('form') ? requestConfig.triggeringEvent?.submitter : elt;
  if (!button?.matches('.rk-btn:not(.rk-btn--icon)')) return;
  Rekta.pending(button, new Promise((done) => {
    xhr.addEventListener('loadend', () => {
      const next = xhr.status < 400 && xhr.getResponseHeader('HX-Redirect');
      if (!next) { done(); return; }
      const retry = setInterval(() => openAgain(next), 5000);
      addEventListener('pagehide', () => { clearInterval(retry); done(); }, { once: true });
    });
  }));
});

// Die nächste Seite kam nicht an, etwa im Funkloch: warten, bis der Server antwortet.
async function openAgain(address) {
  toasts.show('Gespeichert. Warte auf Verbindung …', { key: 'offline' });
  try {
    if ((await fetch('/health', { cache: 'no-store' })).ok) location.assign(address);
  } catch { /* nächster Versuch in fünf Sekunden */ }
}

// Gewichte steigen in den eigenen Stufen, nicht um eins. Vor Rekta.stepper abgefangen.
document.addEventListener('pointerdown', (e) => { if (e.target.closest('[data-weights] [data-rk-step]')) e.stopPropagation(); }, true);
document.addEventListener('click', (e) => {
  const button = e.target.closest('[data-weights] [data-rk-step]');
  if (!button) return;
  e.stopPropagation();
  const box = button.parentElement, input = box.querySelector('input');
  const steps = box.dataset.weights.split(' ').map(Number), weight = parseFloat(input.value.replace(',', '.')) || 0;
  const next = button.dataset.rkStep > 0 ? steps.find((step) => step > weight) ?? weight : steps.findLast((step) => step < weight) ?? 0;
  input.value = next ? String(next).replace('.', ',') : '';
  input.dispatchEvent(new Event('input', { bubbles: true }));
}, true);

// Felder mit data-error sagen selbst, was fehlt: der Satz steht darunter, das Feld winkt einmal.
function complain(input) {
  const field = input.closest('.rk-field'), { ms, px, value } = Rekta.tokens;
  let hint = field.querySelector('.rk-hint');
  if (!hint) {
    hint = document.createElement('span');
    hint.className = 'rk-hint';
    hint.id = input.id + '-hint';
    hint.setAttribute('role', 'alert');
    field.append(hint);
    input.setAttribute('aria-describedby', hint.id);
  }
  hint.textContent = input.dataset.error;
  field.dataset.status = 'error';
  input.setAttribute('aria-invalid', 'true');
  const out = ms('--rk-duration-press'), back = ms('--rk-duration-short');
  if (out) input.animate([{ transform: 'none' }, { transform: `translateX(${px('--rk-nudge-distance')}px)`, offset: out / (out + back), easing: value('--rk-ease-landing') }, { transform: 'none' }], { duration: out + back });
}
document.addEventListener('submit', (e) => {
  const wrong = [...e.target.querySelectorAll('[data-error]')].filter((input) => !input.checkValidity());
  if (!wrong.length) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  wrong.forEach(complain);
  wrong[0].focus();
}, true);
document.addEventListener('input', (e) => {
  if (e.target.getAttribute('aria-invalid') !== 'true' || !e.target.checkValidity()) return;
  const field = e.target.closest('.rk-field');
  delete field.dataset.status;
  field.querySelector('.rk-hint').remove();
  e.target.removeAttribute('aria-invalid');
  e.target.removeAttribute('aria-describedby');
});

// Rückfrage im Stil der App statt window.confirm().
document.addEventListener('htmx:confirm', (e) => {
  const { question, elt } = e.detail;
  if (!question) return;
  e.preventDefault();
  Rekta.confirm({ title: question, text: elt.dataset.confirmText || '', ok: elt.dataset.confirmOk || elt.textContent.trim(), cancel: elt.dataset.confirmCancel || 'abbrechen', safe: 'cancel' })
    .then((yes) => { if (yes) e.detail.issueRequest(true); });
});

// Fehler stehen dort, wo man sie auslöst: im Formular, sonst als Toast.
function showError(elt, message) {
  const form = elt.closest('form');
  if (!form) { toasts.show(message, { status: 'error' }); return; }
  let box = form.querySelector('.rk-errors');
  if (!box) {
    box = document.createElement('div');
    box.className = 'rk-errors';
    box.tabIndex = -1;
    box.setAttribute('role', 'alert');
    // Über den Feldern schöbe es im Training den Knopf unter dem Finger weg.
    if (form.id === 'set-form') form.append(box); else form.prepend(box);
  }
  const line = document.createElement('p');
  line.textContent = message;
  box.replaceChildren(line);
  box.focus();
}
document.addEventListener('htmx:responseError', (e) => {
  const { status, responseText } = e.detail.xhr;
  showError(e.detail.elt, status === 422 ? 'Eine Eingabe ist nicht lesbar. Prüfe die Zahlen.' : responseText || 'Das hat nicht geklappt. Versuch es noch einmal.');
});
document.addEventListener('htmx:sendError', (e) => showError(e.detail.elt, 'Keine Verbindung zum Server. Deine Eingabe steht noch hier.'));

// Nach dem Anlegen: Formular leeren und Blatt schließen.
document.addEventListener('htmx:afterRequest', (e) => {
  const form = e.detail.elt.closest('form');
  if (!e.detail.successful || !form) return;
  form.querySelector('.rk-errors')?.remove();
  const sheet = form.closest('dialog');
  if (sheet && !e.detail.xhr.getResponseHeader('HX-Redirect')) { form.reset(); sheet.close(); }
});
