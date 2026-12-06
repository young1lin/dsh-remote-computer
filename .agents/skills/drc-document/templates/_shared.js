/* drc-document shared behaviour v2 — build_docs.py inlines this file byte-identical, once per page.
   Progressive enhancement only: without JS every page stays complete and readable.
   1. contents: mark the section in view
   2. print: the toolbar button, and open every <details> while printing
   3. code: copy buttons
   4. decisions: remember the reader's picks and build a reply to paste back into the chat
   Pages are permanently light: nothing here reads or writes a theme preference. */
(function () {
  'use strict';
  var doc = document;
  function all(selector, root) { return Array.prototype.slice.call((root || doc).querySelectorAll(selector)); }
  function remember(key, value) {
    try {
      if (value === undefined) { return window.localStorage.getItem(key); }
      if (value === null) { window.localStorage.removeItem(key); } else { window.localStorage.setItem(key, value); }
    } catch (e) { return null; }
  }

  /* 1. contents */
  var links = all('.toc a[href^="#"]');
  var byId = {};
  links.forEach(function (a) { byId[a.getAttribute('href').slice(1)] = a; });
  var sections = all('main section.sec[id]').filter(function (s) { return byId[s.id]; });
  var current = null;
  function mark(link) {
    if (!link || link === current) { return; }
    links.forEach(function (a) { a.classList.remove('on'); });
    link.classList.add('on');
    current = link;
  }
  /* A short last section cannot scroll up into the band, so the end of the page counts as in view. */
  function atPageEnd() {
    return window.pageYOffset > 0 && window.innerHeight + window.pageYOffset >= doc.documentElement.scrollHeight - 8;
  }
  function markInView(entries) {
    var last = sections[sections.length - 1];
    if (atPageEnd() && last) { mark(byId[last.id]); return; }
    entries.forEach(function (entry) {
      if (entry.isIntersecting && byId[entry.target.id]) { mark(byId[entry.target.id]); }
    });
  }
  if ('IntersectionObserver' in window && links.length) {
    var observer = new IntersectionObserver(markInView, { rootMargin: '-10% 0px -70% 0px' });
    sections.forEach(function (s) { observer.observe(s); });
    var timer = 0;
    window.addEventListener('scroll', function () {
      if (timer) { return; }
      timer = window.setTimeout(function () { timer = 0; if (atPageEnd()) { markInView([]); } }, 80);
    }, { passive: true });
  }

  /* 2. print */
  var openedForPrint = [];
  all('[data-print]').forEach(function (button) {
    button.addEventListener('click', function () { window.print(); });
  });
  window.addEventListener('beforeprint', function () {
    openedForPrint = all('details:not([open])');
    openedForPrint.forEach(function (d) { d.open = true; });
  });
  window.addEventListener('afterprint', function () {
    openedForPrint.forEach(function (d) { d.open = false; });
    openedForPrint = [];
  });

  /* 3. code */
  function flash(button, text) {
    var previous = button.textContent;
    button.textContent = text;
    button.classList.add('is-done');
    window.setTimeout(function () { button.textContent = previous; button.classList.remove('is-done'); }, 1400);
  }
  function copyText(text, done, fail) {
    function fallback() {
      var area = doc.createElement('textarea');
      area.value = text;
      area.setAttribute('readonly', '');
      area.style.position = 'fixed';
      area.style.left = '-9999px';
      doc.body.appendChild(area);
      area.select();
      var ok = false;
      try { ok = doc.execCommand('copy'); } catch (e) { ok = false; }
      doc.body.removeChild(area);
      if (ok) { done(); } else { fail(); }
    }
    if (navigator.clipboard && window.isSecureContext) {
      navigator.clipboard.writeText(text).then(done, fallback);
    } else { fallback(); }
  }
  all('[data-copy]').forEach(function (button) {
    button.addEventListener('click', function () {
      var box = button.parentNode;
      var code = box ? box.querySelector('pre > code') : null;
      copyText(code ? code.textContent : '', function () { flash(button, 'Copied'); }, function () { flash(button, 'Copy failed'); });
    });
  });

  /* 4. decisions */
  all('[data-decisions]').forEach(function (group) {
    var boxes = all('input[type=radio]', group).filter(function (b) { return !b.disabled; });
    if (!boxes.length) { return; }
    var owner = group.closest ? group.closest('[id]') : null;
    var key = 'drcdoc-decisions:' + location.pathname + '#' + (owner ? owner.id : 'page');
    var names = [];
    boxes.forEach(function (b) { if (names.indexOf(b.name) < 0) { names.push(b.name); } });
    var hint = group.querySelector('.d-hint');
    function paint() {
      all('label.opt', group).forEach(function (label) {
        var input = label.querySelector('input');
        label.classList.toggle('is-on', !!(input && input.checked));
      });
    }
    function restore() {
      var saved = {};
      try { saved = JSON.parse(remember(key) || '{}') || {}; } catch (e) { saved = {}; }
      boxes.forEach(function (b) { b.checked = String(saved[b.name] || '') === b.value; });
      paint();
    }
    function save() {
      var data = {};
      boxes.forEach(function (b) { if (b.checked) { data[b.name] = b.value; } });
      remember(key, JSON.stringify(data));
    }
    function isRecommended(b) {
      var label = b.parentNode;
      return !!(label && label.classList && label.classList.contains('is-rec'));
    }
    restore();
    group.addEventListener('change', function () {
      paint();
      save();
      if (hint) { hint.textContent = 'Your picks are saved; copy the reply and paste it back into the chat.'; }
    });
    var copy = group.querySelector('[data-copy-decisions]');
    if (copy) {
      copy.addEventListener('click', function () {
        var lines = [];
        var everyQuestionHasRecommendation = names.every(function (name) {
          return boxes.some(function (b) { return b.name === name && isRecommended(b); });
        });
        names.forEach(function (name) {
          boxes.forEach(function (b) {
            if (b.name !== name || !b.checked) { return; }
            var label = b.parentNode;
            var text = label ? label.querySelector('.tx') : null;
            lines.push(name.toUpperCase() + ' (' + b.value + ') ' + (text ? text.textContent : ''));
          });
        });
        var reply = lines.length ? lines.join('; ') : (everyQuestionHasRecommendation ? 'All as recommended.' : '(nothing selected yet)');
        copyText(reply, function () { flash(copy, 'Reply copied'); }, function () { flash(copy, 'Copy failed'); });
      });
    }
    var reset = group.querySelector('[data-reset-decisions]');
    if (reset) {
      reset.addEventListener('click', function () {
        boxes.forEach(function (b) { b.checked = false; });
        remember(key, null);
        paint();
        if (hint) { hint.textContent = 'Selection cleared; questions without a pick follow the recommendation.'; }
      });
    }
  });
})();
