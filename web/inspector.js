const toggle = document.getElementById('inspect');
const panel = document.getElementById('inspector');
const events = document.getElementById('events');
const pause = document.getElementById('pause-log');
const encoder = new TextEncoder();
const time = new Intl.DateTimeFormat('en-GB', {timeStyle: 'medium'});

function show(open) {
  const feed = document.getElementById('feed');
  const pinned = feed.scrollHeight - feed.scrollTop - feed.clientHeight < 60;
  toggle.setAttribute('aria-expanded', open);
  panel.hidden = !open;
  if (pinned) feed.scrollTop = feed.scrollHeight;
}

toggle.onclick = () => show(panel.hidden);
document.getElementById('hide-log').onclick = () => show(false);
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && !document.querySelector('dialog[open]')) show(false);
});

let paused = false;
pause.onclick = () => {
  paused = !paused;
  pause.textContent = paused ? 'Resume' : 'Pause';
};
document.getElementById('clear-log').onclick = () => events.replaceChildren();

export function reset(url) {
  document.getElementById('endpoint').textContent = url;
  events.replaceChildren();
  if (paused) pause.click();
}

export function record(direction, event, raw) {
  if (paused) return;
  const entry = document.createElement('details');
  const label = document.createElement('summary');
  label.className = direction;
  const timestamp = document.createElement('time');
  timestamp.textContent = time.format(new Date());
  const size = document.createElement('span');
  size.textContent = encoder.encode(raw).length + ' B';
  label.append(timestamp, event.type, size);
  entry.append(label);
  // Keep a short preview even when a history page contains large messages.
  const preview = raw.length > 4096 ? raw.slice(0, 4096) + '…' : JSON.stringify(event, null, 2);
  const json = document.createElement('pre');
  json.textContent = preview;
  entry.append(json);
  events.prepend(entry);
  if (events.childElementCount > 40) events.lastChild.remove();
}
