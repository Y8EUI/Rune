const K = {
  // A scripted pointer and mouse click, for an element a real click cannot reach.
  fire(el) {
    const r = el.getBoundingClientRect(), o = { bubbles: true, cancelable: true, view: window, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0 };
    for (const t of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click'])
      el.dispatchEvent(t.startsWith('pointer') ? new PointerEvent(t, { ...o, pointerId: 1, pointerType: 'mouse', isPrimary: true }) : new MouseEvent(t, o));
  },
  visible(el) { const r = el && el.getBoundingClientRect(); return !!r && r.width > 0 && r.height > 0; },
  byText(words, root, sel) { return [...(root || document).querySelectorAll(sel || '[role=button],button')].find(b => words.includes(b.innerText.trim()) && K.visible(b)); },
  spanButton(words, root) {
    const s = [...(root || document).querySelectorAll('span')].find(s => s.childElementCount === 0 && words.includes(s.textContent.trim()) && K.visible(s));
    return s && s.closest('[role=button],button,a');
  },
  enabled(el) { return !!el && !el.disabled && el.getAttribute('aria-disabled') !== 'true' && el.getAttribute('data-loading') !== 'true'; },
  dialog() { return document.querySelector('[role=dialog]'); },
  // The dialog's own action beside its heading (Next, Share) in any language: the last worded button in the heading's row.
  headerAction(d) {
    const h = d && d.querySelector('h1,h2,[role=heading]');
    if (!h) return null;
    for (let box = h.parentElement, i = 0; box && i < 4 && d.contains(box); box = box.parentElement, i++) {
      const found = [...box.querySelectorAll('[role=button],button')].filter(b => !b.contains(h) && K.visible(b) && b.innerText.trim() && b.innerText.trim() !== h.innerText.trim());
      if (found.length) return found[found.length - 1];
    }
    return null;
  },
  // The crop menu's option that is not a ratio (1:1, 4:5, 16:9): the clip's own shape.
  cropOriginal(d) {
    const ratio = /^\s*\d+\s*:\s*\d+\s*$/;
    const r = [...(d || document).querySelectorAll('[role=button],button')].find(b => K.visible(b) && ratio.test(b.innerText));
    for (let box = r && r.parentElement, i = 0; box && i < 4; box = box.parentElement, i++) {
      const o = [...box.querySelectorAll('[role=button],button')].find(b => K.visible(b) && b.innerText.trim() && !ratio.test(b.innerText));
      if (o) return o;
    }
    return null;
  }
};
