import { record, reset } from './inspector.js';

const $ = selector => document.querySelector(selector);
const feed = $('#feed');
const log = $('#messages');
const input = $('#text');
const typing = new Map();
const roomPattern = /^[a-z0-9-]{1,32}$/;
const namePattern = /^[A-Za-z0-9_-]{1,24}$/;

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function icon(id, className) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const use = document.createElementNS(svg.namespaceURI, 'use');
  use.setAttribute('href', '#' + id);
  if (className) svg.setAttribute('class', className);
  svg.append(use);
  return svg;
}

function avatar(name) {
  const block = element('div', 'avatar');
  if (name.startsWith('fox_')) {
    block.append(icon('fox', 'animal'));
  } else {
    const colors = ['blue', 'lilac', 'mint', 'pink'];
    const sum = Array.from(name).reduce((n, ch) => n + ch.charCodeAt(0), 0);
    block.classList.add(colors[sum % colors.length]);
    block.textContent = name.slice(0, 2).toUpperCase();
  }
  return block;
}

let noticeTimer;
function notify(text) {
  $('#notice').textContent = text;
  $('#notice').hidden = false;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => $('#notice').hidden = true, 3200);
}

const randomDigits = () => Math.floor(1000 + Math.random() * 9000);
let name = sessionStorage.getItem('name') || 'fox_' + randomDigits();
let room, socket, retryTimer, pending;
let retry = 500;
let ready = false;
let people = [];
let rooms = {general: 0, rust: 0, 'off-topic': 0};

function showRooms() {
  const names = ['general', ...Object.keys(rooms).filter(key => key !== 'general')];
  if (!names.includes(room)) names.push(room);
  const links = names.map(key => {
    const link = element('a');
    link.href = '#' + key;
    link.title = '#' + key;
    link.append(icon('hash'), element('span', '', key));
    if (key === room) link.setAttribute('aria-current', 'page');
    if (Object.hasOwn(rooms, key) && rooms[key]) link.append(element('small', '', rooms[key]));
    link.onclick = () => menu(false);
    return link;
  });
  $('#rooms').replaceChildren(...links);
}

function presence(names) {
  people = names;
  $('#online span').textContent = names.length + ' online';
  $('#count').textContent = names.length;
  $('#members').replaceChildren(...names.map(person => {
    const row = element('li');
    row.append(avatar(person), element('span', '', person));
    if (person === name) row.append(element('small', '', '(you)'));
    return row;
  }));
  for (const person of typing.keys()) if (!people.includes(person)) stopTyping(person);
}

function stopTyping(person) {
  clearTimeout(typing.get(person));
  typing.delete(person);
  showTyping();
}

function showTyping() {
  const names = [...typing.keys()];
  $('#typing').textContent = names.length > 1 ? names.join(', ') + ' are typing…' :
    names.length ? names[0] + ' is typing…' : '';
}

const timeFormat = new Intl.DateTimeFormat(undefined, {hour: 'numeric', minute: '2-digit'});
const dateFormat = new Intl.DateTimeFormat(undefined, {month: 'short', day: 'numeric', year: 'numeric'});

function message(post) {
  const row = element('article');
  row.id = 'post-' + post.id;
  const content = element('div');
  const clock = element('time', '', timeFormat.format(post.sent_at));
  clock.dateTime = new Date(post.sent_at).toISOString();
  clock.title = new Date(post.sent_at).toLocaleString();
  content.append(element('strong', '', post.name), clock, element('p', '', post.text));
  row.append(avatar(post.name), content);
  return row;
}

let posts = [];
function append(post) {
  $('#welcome').hidden = true;
  $('#beginning').hidden = !$('#earlier').hidden;
  const day = dateFormat.format(post.sent_at);
  if (!posts.length || dateFormat.format(posts.at(-1).sent_at) !== day) {
    log.append(element('div', 'day', day === dateFormat.format(new Date()) ? 'Today' : day));
  }
  posts.push(post);
  log.append(message(post));

  // Bound the live transcript to the same window as the database.
  if (posts.length > 1000) {
    const expired = document.getElementById('post-' + posts.shift().id);
    const heading = expired.previousElementSibling;
    expired.remove();
    if (heading.nextElementSibling.classList.contains('day')) heading.remove();
    $('#earlier').hidden = true;
    $('#beginning').hidden = false;
  }
}

function historyPage(page, older = false) {
  const offset = feed.scrollHeight - feed.scrollTop;
  const list = older ? page.posts.concat(posts) : page.posts;
  posts = [];
  log.replaceChildren();
  $('#welcome').hidden = list.length > 0;
  $('#beginning').hidden = !list.length || page.more;
  $('#earlier').disabled = false;
  $('#earlier').hidden = !page.more;
  list.forEach(append);
  if (older) feed.scrollTop = feed.scrollHeight - offset;
  else bottom();
}

function bottom() {
  feed.scrollTop = feed.scrollHeight;
  $('#latest').hidden = true;
}

$('#latest').onclick = bottom;
const nearEnd = () => feed.scrollHeight - feed.clientHeight - feed.scrollTop < 60;
feed.onscroll = () => { if (nearEnd()) $('#latest').hidden = true; };
$('#earlier').onclick = () => {
  $('#earlier').disabled = send({type: 'history', before: posts[0].id});
};

function received(event) {
  switch (event.type) {
    case 'welcome':
      sessionStorage.setItem('name', name);
      retry = 500;
      connected(true);
      showTyping();
      historyPage(event.history);
      send({type: 'watch_rooms'});
      break;
    case 'presence':
      presence(event.names);
      break;
    case 'rooms':
      rooms = event.rooms;
      showRooms();
      break;
    case 'typing':
      clearTimeout(typing.get(event.name));
      typing.set(event.name, setTimeout(() => stopTyping(event.name), 3800));
      showTyping();
      break;
    case 'history':
      historyPage(event, true);
      if (destination) jumpTo(destination);
      break;
    case 'results':
      showResults(event);
      break;
    case 'message': {
      const mine = event.name === name;
      const follow = mine || nearEnd();
      if (mine) {
        // Don't erase edits made while waiting for the server's echo.
        if (input.value === pending) input.value = '';
        pending = null;
        compose();
      }
      stopTyping(event.name);
      append(event);
      if (follow) bottom();
      else $('#latest').hidden = false;
      break;
    }
    case 'error':
      destination = null;
      pending = null;
      compose();
      $('#earlier').disabled = false;
      if (event.code === 'name_taken') {
        name = name.slice(0, 19) + '_' + randomDigits();
        notify('Nickname already in use. Connected as ' + name + '.');
        connect();
      } else if (event.code === 'room_limit') {
        notify(event.message);
        location.hash = 'general';
      } else {
        notify(event.message);
      }
  }
}

function send(event) {
  if (!ready || socket.readyState !== WebSocket.OPEN) return false;
  const raw = JSON.stringify(event);
  socket.send(raw);
  record('sent', event, raw);
  return true;
}

function connected(value) {
  ready = value;
  document.body.classList.toggle('connected', value);
  $('#status').textContent = value ? 'Connected' : 'Connecting…';
  if (!value) {
    pending = null;
    presence([]);
  }
  compose();
}

function connect() {
  clearTimeout(retryTimer);
  destination = null;
  $('#search').close();
  socket?.close();
  const target = location.hash.slice(1);
  const next = roomPattern.test(target) ? target : 'general';
  if (room !== next) {
    room = next;
    historyPage({posts: [], more: false});
    input.value = sessionStorage.getItem('draft:' + room) || '';
  }
  $('#nickname').textContent = name;
  $('#my-avatar').replaceChildren(avatar(name));
  document.querySelectorAll('.room').forEach(node => node.textContent = room);
  document.title = '#' + room + ' · Sideband';
  input.placeholder = 'Message #' + room;
  connected(false);
  showRooms();

  const url = new URL('/ws', location.href);
  url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
  url.search = new URLSearchParams({name, room});
  const ws = socket = new WebSocket(url);
  reset(url.href);
  ws.onmessage = e => {
    if (ws !== socket) return;
    const event = JSON.parse(e.data);
    record('received', event, e.data);
    received(event);
  };
  ws.onclose = () => {
    if (ws !== socket) return;
    connected(false);
    $('#status').textContent = 'Reconnecting…';
    $('#typing').textContent = 'Disconnected. Reconnecting…';
    retryTimer = setTimeout(connect, retry + Math.random() * 250);
    retry = Math.min(retry * 2, 12000);
  };
}

function compose() {
  const length = Array.from(input.value).length;
  input.style.height = 'auto';
  input.style.height = input.scrollHeight + 'px';
  $('#send').disabled = !ready || !!pending || length > 2000 || !input.value.trim();
  $('#length').textContent = length + ' / 2000';
  $('#length').classList.toggle('invalid', length > 2000);
  $('#typing').hidden = length > 2000;
  if (length) sessionStorage.setItem('draft:' + room, input.value);
  else sessionStorage.removeItem('draft:' + room);
}

let lastTyping = 0;
input.oninput = () => {
  compose();
  if (input.value && people.length > 1 && Date.now() - lastTyping > 2000) {
    send({type: 'typing'});
    lastTyping = Date.now();
  }
};
input.onkeydown = event => {
  if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    if (!$('#send').disabled) $('#composer').requestSubmit();
  }
};
$('#composer').onsubmit = event => {
  event.preventDefault();
  if (!$('#send').disabled && send({type: 'say', text: input.value})) {
    pending = input.value;
    compose();
    input.focus();
  }
};

function menu(open) {
  document.body.classList.toggle('open', open);
}
$('#menu-open').onclick = () => menu(true);
$('#dismiss').onclick = $('#shade').onclick = () => menu(false);
window.addEventListener('keydown', event => {
  if (event.key === 'Escape') menu(false);
});

const edit = $('#edit');
const value = $('#value');
function editField(isName) {
  menu(false);
  $('#edit h2').textContent = isName ? 'Edit nickname' : 'New room';
  $('#edit label').textContent = isName ? 'Nickname' : 'Room name';
  value.value = isName ? name : '';
  value.maxLength = isName ? 24 : 32;
  value.placeholder = isName ? 'Nickname' : 'e.g. night-shift';
  value.setCustomValidity('');
  value.oninput = () => value.setCustomValidity('');
  $('#edit p').textContent = isName ? 'Use letters, numbers, hyphens or underscores.' :
    'Rooms are public. Use lowercase letters, numbers or hyphens.';
  $('#edit .primary').textContent = isName ? 'Save changes' : 'Create or join';
  $('#edit form').onsubmit = event => {
    event.preventDefault();
    const text = value.value.trim();
    if (!(isName ? namePattern : roomPattern).test(text)) {
      value.setCustomValidity($('#edit p').textContent);
    } else if (isName && people.some(n => n !== name && n.toLowerCase() === text.toLowerCase())) {
      value.setCustomValidity('Someone in the room already uses this name.');
    }
    if (!value.reportValidity()) return;
    edit.close();
    if (!isName) location.hash = text;
    else if (text !== name) {
      name = text;
      connect();
    }
  };
  edit.showModal();
  value.focus();
  value.select();
}

$('#profile').onclick = () => editField(true);
$('#add').onclick = () => editField(false);
document.querySelectorAll('.cancel').forEach(button => {
  button.onclick = () => button.closest('dialog').close();
});
document.querySelectorAll('.copy').forEach(button => {
  button.onclick = async () => {
    const link = location.origin + '/#' + room;
    try {
      await navigator.clipboard.writeText(link);
      notify('Room link copied');
    } catch {
      $('#share input').value = link;
      $('#share').showModal();
      $('#share input').select();
    }
  };
});

const picker = $('#picker');
for (const emoji of ['😀','😂','😊','😍','🥳','😅','🙃','😭','😎','🤔','😮','🫠',
                     '👍','👎','👋','🙌','👏','🙏','❤️','🔥','🎉','🦀','🚀','✅']) {
  const button = element('button', '', emoji);
  button.type = 'button';
  button.onclick = () => {
    input.setRangeText(emoji, input.selectionStart, input.selectionEnd, 'end');
    picker.hidePopover();
    input.focus();
    compose();
  };
  picker.append(button);
}

const search = $('#search');
const query = $('#query');
let debounce, destination;

$('#find').onclick = () => {
  query.value = '';
  $('#matches').replaceChildren();
  $('#summary').textContent = 'Search the last 1,000 messages in this room.';
  search.showModal();
};
window.addEventListener('keydown', event => {
  if (event.key !== '/' || event.altKey || event.ctrlKey || event.metaKey) return;
  if (document.querySelector('dialog[open]') || event.target === input) return;
  event.preventDefault();
  $('#find').click();
});

query.oninput = () => {
  clearTimeout(debounce);
  const text = query.value.trim();
  $('#matches').replaceChildren();
  $('#summary').textContent = text ? 'Searching…' : 'Search the last 1,000 messages in this room.';
  if (text) debounce = setTimeout(() => {
    if (search.open && !send({type: 'search', query: text})) {
      $('#summary').textContent = 'Waiting for a connection.';
    }
  }, 300);
};

function showResults(event) {
  if (!search.open || query.value.trim() !== event.query) return;
  const n = event.posts.length;
  $('#summary').textContent = n === 0 ? 'No messages found.' : n === 25 ? 'Latest 25 matches' :
    n === 1 ? '1 match' : n + ' matches';
  $('#matches').replaceChildren(...event.posts.map(post => {
    const hit = element('button');
    hit.append(element('strong', '', post.name), element('time', '', dateFormat.format(post.sent_at)));
    const start = Math.max(0, post.text.toLowerCase().indexOf(event.query.toLowerCase()) - 50);
    hit.append(element('span', '', (start ? '…' : '') + post.text.slice(start, start + 180)));
    hit.onclick = () => {
      search.close();
      jumpTo(post.id);
    };
    return hit;
  }));
}

function jumpTo(id) {
  destination = null;
  const row = document.getElementById('post-' + id);
  if (row) {
    row.scrollIntoView({block: 'center'});
    row.animate([{backgroundColor: '#ffe0c5'}, {backgroundColor: 'transparent'}], 2400);
  } else if (!$('#earlier').hidden) {
    destination = id;
    // Pace older-page requests within the same command budget as chat.
    setTimeout(() => { if (destination === id) $('#earlier').click(); }, 320);
  } else {
    notify('That message is no longer in the room history.');
  }
}

window.addEventListener('hashchange', connect);
window.addEventListener('online', () => { if (!ready) connect(); });
connect();
