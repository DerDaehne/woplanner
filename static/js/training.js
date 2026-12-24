// Das laufende Training. Nach jedem Satz schickt der Server die ganze Seite,
// getauscht wird nur, was neu ist: so sieht man, was der Druck bewirkt hat.
const page = document.getElementById('training');
const find = (selector) => page.querySelector(selector);
const { ms, px, value: token } = Rekta.tokens;

// Das Nächste am gleichen Ort: kommt von der Seite herein.
function sideways(el) {
  const duration = 0.75 * ms('--rk-duration-moderate');
  if (duration) el.animate([{ opacity: 0, transform: `translateX(${px('--rk-slide-distance')}px)` }, { opacity: 1, transform: 'none' }], { duration, easing: token('--rk-ease-out') });
}

// Pause ----------------------------------------------------------------------
// Die Uhr rechnet aus dem Endzeitpunkt, nicht aus gezählten Takten: so stimmt
// sie auch, wenn das Handy zwischendurch gesperrt war.
let end = 0;
const isResting = () => !!find('#rest') && !find('#rest').inert;

function show(face, moving) {
  const next = find('#next'), rest = find('#rest');
  if (!rest || !face.inert) return;
  const focusIsGoing = find('#rest-skip').parentElement.contains(document.activeElement);
  next.inert = face === rest;
  rest.inert = face === next;
  if (focusIsGoing) find('#set-done').focus({ preventScroll: true });
  if (moving) sideways(face);
}

function remember() {
  try { localStorage.setItem('rest', JSON.stringify({ set: find('#rest').dataset.set, end })); } catch { /* gilt dann nur für diese Ansicht */ }
}

function startRest(moving) {
  const rest = find('#rest');
  if (!rest?.dataset.set) return;
  let known = {};
  try { known = JSON.parse(localStorage.getItem('rest')) || {}; } catch { /* dann zählt der Server */ }
  end = known.set === rest.dataset.set ? known.end : Date.now() + rest.dataset.left * 1000;
  remember();
  if (end <= Date.now()) return;
  show(rest, moving);
  tick();
}

function tick() {
  if (!isResting()) return;
  const left = Math.ceil((end - Date.now()) / 1000);
  if (left <= 0) {
    show(find('#next'), true);
    if (left > -3) navigator.vibrate?.([200, 100, 200]);
    return;
  }
  const text = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}`;
  // Ohne Rekta.roll(): daneben wird getippt, und in Safari schiebt es die Seite.
  const clock = find('#rest [role=timer]');
  if (clock.textContent !== text) clock.textContent = text;
}
setInterval(tick, 250);
document.addEventListener('visibilitychange', tick);
page.addEventListener('click', (e) => {
  if (e.target.closest('#rest-more')) { end += 30000; remember(); tick(); }
  if (e.target.closest('#rest-skip')) { end = 0; remember(); show(find('#next'), true); }
});

// Eingabe --------------------------------------------------------------------
// Der nächste Satz steht groß da und folgt dem, was man einträgt.
page.addEventListener('input', (e) => {
  const form = e.target.closest('#set-form');
  if (!form || ![form.weight, form.reps].every((field) => field.checkValidity())) return;
  const goal = find('#goal'), timed = goal.dataset.timed === 'true';
  const weight = form.weight.value.replace('.', ',');
  goal.textContent = parseFloat(weight.replace(',', '.'))
    ? `${weight}\u00a0kg ×\u00a0${form.reps.value}${timed ? '\u00a0s' : ''}`
    : `${form.reps.value}\u00a0${timed ? 's' : 'Wdh.'}`;
});

// Speichern ------------------------------------------------------------------
// Kommt die Antwort nicht an, drückt man noch einmal. Dieselbe Kennung sagt dem
// Server dann, dass es derselbe Satz ist.
const newId = () => ([1e7] + -1e3 + -4e3 + -8e3 + -1e11).replace(/[018]/g, (c) => (c ^ (crypto.getRandomValues(new Uint8Array(1))[0] & (15 >> (c / 4)))).toString(16));
let setId = newId();
document.addEventListener('htmx:configRequest', (e) => {
  if (e.detail.elt.id === 'set-form') e.detail.parameters.set_id = setId;
});

// Der Knopf für den nächsten Satz liegt dort, wo man eben gedrückt hat: ein
// schneller zweiter Druck gilt noch dem alten.
const SETTLE_MS = 700;
let settled = 0;
document.addEventListener('submit', (e) => {
  if (e.target.id !== 'set-form' || performance.now() >= settled) return;
  e.preventDefault();
  e.stopImmediatePropagation();
}, true);

document.addEventListener('htmx:beforeSwap', (e) => {
  if (e.detail.xhr.status >= 400) return;
  const fresh = new DOMParser().parseFromString(e.detail.xhr.responseText, 'text/html').getElementById('training');
  if (!fresh) return;
  e.detail.shouldSwap = false;
  const saved = e.detail.requestConfig.elt.id === 'set-form';
  const typed = saved || page.dataset.entry !== fresh.dataset.entry ? [] : typedValues();
  update(fresh);
  typed.forEach(([name, value]) => {
    const field = find('#set-form')[name];
    field.value = value;
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  if (saved) {
    settled = performance.now() + SETTLE_MS;
    document.getElementById('said').textContent = `Gespeichert. ${find('progress').value} von ${find('progress').max} Sätzen.`;
  }
});

// Was für den nächsten Satz schon eingetragen ist, bleibt beim Ändern eines anderen stehen.
function typedValues() {
  const form = find('#set-form');
  if (!form) return [];
  return [form.weight, form.reps].filter((field) => field.value !== field.defaultValue).map((field) => [field.name, field.value]);
}

function replace(part, fresh) {
  part.replaceChildren(...fresh.childNodes);
  part.querySelectorAll('.rk-stepper').forEach((el) => Rekta.stepper(el));
  htmx.process(part);
}

function update(fresh) {
  setId = newId();
  const sameExercise = page.dataset.entry === fresh.dataset.entry;
  const lastRest = find('#rest')?.dataset.set;
  const done = find('progress').value;
  const hadFocus = find('[data-part=now]').contains(document.activeElement);
  const sheet = find('dialog[open]');
  page.dataset.entry = fresh.dataset.entry;
  history.replaceState(null, '', fresh.dataset.address);

  for (const part of page.querySelectorAll('[data-part]')) {
    const next = fresh.querySelector(`[data-part=${part.dataset.part}]`);
    // Ein offenes Blatt geht erst zu Ende, app.js schließt es.
    if (part.contains(sheet)) sheet.addEventListener('close', () => replace(part, next), { once: true });
    else replace(part, next);
  }
  if (hadFocus) (find('#set-done') || find('[data-part=now] button')).focus({ preventScroll: true });

  const bar = find('progress'), now = bar.value;
  bar.value = done;
  void bar.offsetWidth;
  bar.value = now;

  updateSets(fresh, sameExercise);
  if (!sameExercise) sideways(find('#exercise'));
  startRest(find('#rest')?.dataset.set !== lastRest);
  offerUndo(fresh);
}

function updateSets(fresh, sameExercise) {
  const list = find('#sets'), known = new Map([...list.children].map((row) => [row.id, row]));
  find('#sets-today').hidden = fresh.querySelector('#sets-today').hidden;
  const added = [];
  Rekta.reflow(list, () => {
    list.replaceChildren(...[...fresh.querySelectorAll('#sets > li')].map((row) => {
      const old = known.get(row.id);
      if (!old) { added.push(row); return row; }
      old.replaceChildren(...row.childNodes);
      return old;
    }));
  }, { size: false });
  if (sameExercise) added.forEach((row) => Rekta.enter(row));
}

// Wegwischen oder Entf, danach „rückgängig“. Eins nach dem anderen, sonst
// überholt eine Antwort die andere und zeigt Gelöschtes wieder an.
let removing = Promise.resolve();
Rekta.removable(find('#sets'), {
  onRemove(row) {
    row.hidden = true;
    const back = () => { row.getAnimations().forEach((a) => a.cancel()); row.removeAttribute('style'); row.hidden = false; };
    removing = removing.then(() => htmx.ajax('POST', row.dataset.remove, { source: row, swap: 'none' })).then(back, back);
  },
});
function offerUndo(from) {
  const removed = from.querySelector('[data-undo]');
  if (removed) toasts.show(removed.textContent, { key: 'undo', windowMs: 8000, undo: () => htmx.ajax('POST', removed.dataset.undo, { swap: 'none' }) });
}

startRest(false);
offerUndo(page);
