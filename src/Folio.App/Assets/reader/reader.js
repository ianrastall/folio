// Folio's EPUB reader page. It shows one spine item at a time in a sandboxed
// iframe (no book scripts run) and lays it out as pages with CSS columns.
// The shell drives it with messages and owns every keyboard shortcut; this
// page forwards keys and reports where the reader is.
//
// Shell to page:  open, goto, next, prev, style
// Page to shell:  ready, position, key, zoom, external, failed
'use strict';

(() => {
  const frame = document.getElementById('page');

  // In the app the host is WebView2. Opened in a browser for testing, the
  // page talks to its own window instead: post {type: ...} messages to it and
  // read what it sent from window.folioSent.
  const host = (window.chrome && window.chrome.webview) || {
    postMessage(m) { (window.folioSent = window.folioSent || []).push(m); },
    addEventListener(type, fn) { window.addEventListener(type, (e) => { if (e.source === window) fn(e); }); },
  };
  const post = (message) => host.postMessage(message);

  const PAD_TOP = 32;
  const PAD_BOTTOM = 32;

  let chapters = [];         // [{url, size}]
  let style = {
    fontSize: 16, lineHeight: 1.625, fontFamily: '', spread: true,
    text: 'CanvasText', link: 'LinkText', selection: 'Highlight', selectionText: 'HighlightText',
  };
  let index = -1;            // spine index shown
  let page = 0;              // page within it
  let pageCount = 1;
  let geometry = null;       // {cols, width, height, gap, column}
  let token = 0;             // bumped on every load; late callbacks compare against it
  let ready = false;         // the current document is laid out and visible
  let pending = null;        // where to go once the loading document is ready

  // ---------------------------------------------------------------- layout

  function measure() {
    const vw = Math.max(1, document.documentElement.clientWidth);
    const vh = Math.max(1, document.documentElement.clientHeight);
    const fs = style.fontSize;
    const gap = Math.round(fs * 3);
    const maxColumn = Math.round(fs * 38);
    const cols = style.spread && vw >= 2 * (Math.round(fs * 24) + gap) ? 2 : 1;
    const target = Math.min(vw, cols * (maxColumn + gap));
    const column = Math.max(1, Math.floor(target / cols) - gap);
    const width = cols * (column + gap);
    return { cols, width, height: vh, gap, column, left: Math.max(0, Math.floor((vw - width) / 2)) };
  }

  function css(g) {
    const s = style;
    const contentHeight = Math.max(1, g.height - PAD_TOP - PAD_BOTTOM);
    const family = s.fontFamily
      ? `body, body :not(code):not(pre):not(kbd):not(samp):not(tt):not(code *):not(pre *) { font-family: ${s.fontFamily} !important; }`
      : '';
    return `
:root { color-scheme: normal !important; }
html {
  margin: 0 !important; padding: 0 !important;
  width: ${g.width}px !important; height: ${g.height}px !important;
  max-width: none !important; max-height: none !important; min-height: 0 !important;
  overflow: hidden !important; background: transparent !important;
  writing-mode: horizontal-tb !important; font-size: ${s.fontSize}px !important;
}
body {
  margin: 0 !important; box-sizing: border-box !important;
  width: ${g.width}px !important; height: ${g.height}px !important;
  max-width: none !important; max-height: none !important; min-height: 0 !important;
  padding: ${PAD_TOP}px ${g.gap / 2}px ${PAD_BOTTOM}px ${g.gap / 2}px !important;
  column-width: ${g.column}px !important; column-gap: ${g.gap}px !important; column-fill: auto !important;
  column-count: auto !important; overflow: visible !important;
  background: transparent !important; color: ${s.text} !important;
  font-size: ${s.fontSize}px !important; line-height: ${s.lineHeight} !important;
  -webkit-text-size-adjust: none; text-size-adjust: none;
  will-change: transform;
}
body *:not(img):not(svg):not(svg *):not(video) {
  color: inherit !important; background-color: transparent !important;
}
body :is(p, li, div, blockquote, dd, dt, td, th, span) { line-height: ${s.lineHeight} !important; }
body :is(h1, h2, h3, h4, h5, h6) { line-height: 1.3 !important; break-after: avoid; }
a, a * { color: ${s.link} !important; }
img, svg, video, canvas {
  max-width: 100% !important; max-height: ${contentHeight}px !important;
  object-fit: contain; box-sizing: border-box; break-inside: avoid;
}
figure, table, pre, blockquote, img { break-inside: avoid; }
pre { white-space: pre-wrap !important; }
table { max-width: 100% !important; }
::selection { background: ${s.selection} !important; color: ${s.selectionText} !important; }
${family}
`;
  }

  function lay(doc) {
    if (style.background) document.documentElement.style.background = style.background;
    const g = measure();
    geometry = g;
    frame.style.left = `${g.left}px`;
    frame.style.width = `${g.width}px`;
    frame.style.height = `${g.height}px`;
    let tag = doc.getElementById('folio-reader-style');
    if (!tag) {
      tag = doc.createElementNS('http://www.w3.org/1999/xhtml', 'style');
      tag.id = 'folio-reader-style';
      (doc.head || doc.documentElement).appendChild(tag);
    }
    tag.textContent = css(g);
    const body = doc.body;
    if (!body) {
      pageCount = 1;
      return;
    }
    body.style.setProperty('transform', 'none', 'important');
    const scroller = doc.scrollingElement || doc.documentElement;
    const total = Math.max(scroller.scrollWidth, body.scrollWidth);
    pageCount = Math.max(1, Math.ceil((total - 1) / g.width));
  }

  function show(p) {
    const doc = frame.contentDocument;
    page = Math.max(0, Math.min(pageCount - 1, p));
    if (doc && doc.body && geometry) {
      // A transform, unlike scrolling, is never clamped, so a last page with
      // one column of a spread lines up like every other page.
      doc.body.style.setProperty('transform', `translateX(${-page * geometry.width}px)`, 'important');
    }
    report();
  }

  function report() {
    if (!ready) return;
    post({ type: 'position', index, page, pageCount, fraction: pageCount > 0 ? page / pageCount : 0 });
  }

  // The page holding an element, from its position with the current transform removed.
  function pageOf(doc, id) {
    if (!id) return 0;
    const el = doc.getElementById(id) || doc.getElementsByName(id)[0];
    if (!el || !geometry) return 0;
    const rect = el.getBoundingClientRect();
    const x = rect.left + page * geometry.width;
    return Math.max(0, Math.floor((x + 1) / geometry.width));
  }

  function apply(target) {
    const doc = frame.contentDocument;
    if (!target || !doc) return show(page);
    if (target.atEnd) return show(pageCount - 1);
    if (target.fragment) return show(pageOf(doc, target.fragment));
    if (typeof target.fraction === 'number') return show(Math.floor(target.fraction * pageCount + 1e-6));
    return show(0);
  }

  function relayout() {
    const doc = frame.contentDocument;
    if (!ready || !doc) return;
    const fraction = pageCount > 0 ? page / pageCount : 0;
    lay(doc);
    show(Math.floor(fraction * pageCount + 1e-6));
  }

  // ---------------------------------------------------------------- loading

  function load(i, target) {
    if (i < 0 || i >= chapters.length) return;
    if (i === index && ready) {
      apply(target);
      return;
    }
    index = i;
    page = 0;
    pending = target || { fraction: 0 };
    ready = false;
    const mine = ++token;
    frame.style.visibility = 'hidden';
    frame.onload = () => prepare(mine, false);
    frame.src = chapters[i].url;
  }

  function prepare(mine, retried) {
    if (mine !== token) return;
    const doc = frame.contentDocument;
    if (!doc || !doc.documentElement) {
      post({ type: 'failed', index, message: 'The chapter could not be shown.' });
      return;
    }
    // Some books ship XHTML that is not well-formed XML. Show it as HTML instead.
    if (!retried && doc.getElementsByTagName('parsererror').length > 0) {
      frame.onload = () => prepare(mine, true);
      frame.src = chapters[index].url + '?as=html';
      return;
    }
    hook(doc);
    lay(doc);
    const finish = () => {
      if (mine !== token) return;
      lay(doc);
      ready = true;
      frame.style.visibility = 'visible';
      apply(pending);
      pending = null;
    };
    settle(doc).then(finish, finish);
  }

  // Waits for fonts and images (which change the page count), at most 1.5 s.
  function settle(doc) {
    const waits = [];
    if (doc.fonts && doc.fonts.ready) waits.push(doc.fonts.ready);
    for (const img of doc.images) {
      if (!img.complete) {
        waits.push(new Promise((resolve) => {
          img.addEventListener('load', resolve, { once: true });
          img.addEventListener('error', resolve, { once: true });
        }));
      }
    }
    const timeout = new Promise((resolve) => setTimeout(resolve, 1500));
    return Promise.race([Promise.all(waits), timeout]);
  }

  // ---------------------------------------------------------------- input

  const FORWARDED = new Set([
    'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' ', 'Escape',
    'F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8', 'F9', 'F10', 'F11', 'F12',
  ]);

  function onKey(e) {
    const editing = e.ctrlKey && !e.altKey && ['c', 'a', 'C', 'A', 'Insert'].includes(e.key);
    if (editing || ['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return;
    if (!(e.ctrlKey || e.altKey || FORWARDED.has(e.key))) return;
    e.preventDefault();
    post({ type: 'key', key: e.key, code: e.code, ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey, repeat: e.repeat });
  }

  let wheelTotal = 0;
  let wheelTime = 0;
  function onWheel(e) {
    e.preventDefault();
    if (e.ctrlKey) {
      post({ type: 'zoom', direction: e.deltaY < 0 ? 1 : -1 });
      return;
    }
    const now = Date.now();
    if (now - wheelTime > 400) wheelTotal = 0;
    wheelTotal += Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
    if (Math.abs(wheelTotal) >= 60 && now - wheelTime > 250) {
      wheelTime = now;
      if (wheelTotal > 0) next(); else prev();
      wheelTotal = 0;
    }
  }

  function onClick(e) {
    const anchor = e.target && e.target.closest && e.target.closest('a[href]');
    if (!anchor) return;
    e.preventDefault();
    const doc = frame.contentDocument;
    let url;
    try {
      url = new URL(anchor.getAttribute('href'), doc.baseURI);
    } catch {
      return;
    }
    if (url.origin !== location.origin) {
      post({ type: 'external', url: url.href });
      return;
    }
    const path = decodeURIComponent(url.pathname);
    const target = chapters.findIndex((c) => decodeURIComponent(new URL(c.url, location.href).pathname) === path);
    if (target >= 0) load(target, { fragment: decodeURIComponent(url.hash.slice(1)) });
  }

  function hook(doc) {
    doc.addEventListener('keydown', onKey, true);
    doc.addEventListener('wheel', onWheel, { passive: false, capture: true });
    doc.addEventListener('click', onClick, true);
    // Images that finish loading after layout change the page count.
    doc.addEventListener('load', (e) => {
      if (e.target && e.target.tagName && e.target.tagName.toLowerCase() === 'img') scheduleRelayout();
    }, true);
  }

  // ---------------------------------------------------------------- navigation

  function next() {
    if (!ready) return;
    if (page < pageCount - 1) show(page + 1);
    else if (index < chapters.length - 1) load(index + 1, { fraction: 0 });
  }

  function prev() {
    if (!ready) return;
    if (page > 0) show(page - 1);
    else if (index > 0) load(index - 1, { atEnd: true });
  }

  let relayoutTimer = 0;
  function scheduleRelayout() {
    clearTimeout(relayoutTimer);
    relayoutTimer = setTimeout(relayout, 120);
  }

  host.addEventListener('message', (e) => {
    const m = e.data || {};
    switch (m.type) {
      case 'open':
        chapters = m.chapters || [];
        if (m.style) style = Object.assign({}, style, m.style);
        index = -1;
        ready = false;
        load(m.index || 0, m.target);
        break;
      case 'goto':
        load(m.index, m.target);
        break;
      case 'next':
        next();
        break;
      case 'prev':
        prev();
        break;
      case 'style':
        style = Object.assign({}, style, m.style);
        relayout();
        break;
      default:
        break;
    }
  });

  // Edit > Copy from the shell, when the book does not have keyboard focus.
  window.folioSelectedText = () => {
    const doc = frame.contentDocument;
    const selection = doc && doc.getSelection();
    return selection ? selection.toString() : '';
  };

  document.addEventListener('keydown', onKey, true);
  document.addEventListener('wheel', onWheel, { passive: false, capture: true });
  window.addEventListener('resize', scheduleRelayout);
  post({ type: 'ready' });
})();
