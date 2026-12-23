// Rekta mit HTMX verbinden. Seitenlogik steht bei der Seite.
Rekta.start({ locale: 'de', strings: RektaStrings.de });

const bar = document.getElementById('bar');
if (bar) Rekta.appbar(bar);
const toasts = Rekta.toaster(document.getElementById('toasts'));

// Knöpfe mit data-open öffnen ihr Blatt.
document.addEventListener('click', (e) => {
  const opener = e.target.closest('[data-open]');
  if (opener) document.getElementById(opener.dataset.open).showModal();
});

// Rückfrage im Stil der App statt window.confirm().
document.addEventListener('htmx:confirm', (e) => {
  const { question, elt } = e.detail;
  if (!question) return;
  e.preventDefault();
  Rekta.confirm({ title: question, text: elt.dataset.confirmText || '', ok: elt.dataset.confirmOk || elt.textContent.trim(), cancel: 'abbrechen', safe: 'cancel' })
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
    form.prepend(box);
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
