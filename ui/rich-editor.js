// The visible editor is a DOM document. Markdown is only its saved projection.
// ClassPingNotes is the compiled web lib/notes.ts module included before this.
(() => {
  const editor = document.getElementById("editor");
  let noteId = "";
  let savedRange = null;
  let saveTimer = null;

  function message(type, body) {
    window.ipc.postMessage(JSON.stringify({ type, id: noteId, body }));
  }

  function markdown() {
    return ClassPingNotes.htmlToMd(editor);
  }

  function publish(save) {
    if (!noteId) return;
    const body = markdown();
    message(save ? "save" : "change", body);
  }

  function changed() {
    publish(false);
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      saveTimer = null;
      publish(true);
    }, 500);
  }

  function flush() {
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = null;
    publish(true);
  }

  function request(action) {
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = null;
    publish(action);
  }

  function rememberSelection() {
    const selection = window.getSelection();
    if (!selection || !selection.rangeCount || !editor.contains(selection.anchorNode)) return;
    savedRange = selection.getRangeAt(0).cloneRange();
  }

  function restoreSelection() {
    editor.focus();
    const selection = window.getSelection();
    if (!selection || !savedRange || !editor.contains(savedRange.commonAncestorContainer)) return;
    selection.removeAllRanges();
    selection.addRange(savedRange);
  }

  function activeBlock() {
    const selection = window.getSelection();
    let node = selection && selection.anchorNode;
    while (node && node !== editor) {
      if (node.nodeType === Node.ELEMENT_NODE && /^(P|H1|H2|H3|LI|BLOCKQUOTE|PRE|DIV)$/.test(node.tagName)) return node;
      node = node.parentNode;
    }
    return null;
  }

  function safeLink() {
    const typed = window.prompt("Link URL (https:// or mailto:)");
    if (!typed) return;
    const url = ClassPingNotes.safeHref(typed);
    if (!url) {
      window.alert("Links must start with https:// or mailto:");
      return;
    }
    document.execCommand("createLink", false, url);
  }

  function pen(name) {
    const colors = {
      red: "#b5382f", orange: "#a2621f", green: "#456f3d",
      blue: "#365d7d", purple: "#6d4e8c",
    };
    const hex = colors[name];
    if (!hex) return;
    document.execCommand("foreColor", false, hex);
    // WebKit may make either a font or a span. Save the pen name on the node,
    // since the shared serializer stores names and discards arbitrary CSS.
    const probe = document.createElement("span");
    probe.style.color = hex;
    const rgb = probe.style.color;
    for (const node of editor.querySelectorAll("font[color], span[style*='color']")) {
      if ((node.style.color || node.getAttribute("color")) === rgb ||
          (node.getAttribute("color") || "").toLowerCase() === hex) {
        node.setAttribute("data-note-color", name);
      }
    }
  }

  function insertHtml(html) {
    document.execCommand("insertHTML", false, html);
  }

  function command(action) {
    restoreSelection();
    switch (action) {
      case "h1": case "h2": case "h3":
        document.execCommand("formatBlock", false, action); break;
      case "body": document.execCommand("formatBlock", false, "p"); break;
      case "bold": case "italic": case "underline":
        document.execCommand(action, false); break;
      case "highlight":
        document.execCommand("styleWithCSS", false, "true");
        document.execCommand("hiliteColor", false, "#fff3a3");
        document.execCommand("styleWithCSS", false, "false"); break;
      case "ink": document.execCommand("removeFormat", false); break;
      case "bullet": document.execCommand("insertUnorderedList", false); break;
      case "numbered": document.execCommand("insertOrderedList", false); break;
      case "checklist": {
        document.execCommand("insertUnorderedList", false);
        const list = activeBlock()?.closest("ul");
        if (list) {
          list.setAttribute("data-checklist", "");
          for (const li of list.children) li.setAttribute("data-checked", "false");
        }
        break;
      }
      case "quote": document.execCommand("formatBlock", false, "blockquote"); break;
      case "code": {
        const selected = window.getSelection()?.toString() || "code";
        insertHtml(`<code>${selected.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;")}</code>`);
        break;
      }
      case "code-block": document.execCommand("formatBlock", false, "pre"); break;
      case "columns": insertHtml('<div class="note-cols" data-cols><div class="note-col" data-col><p><br></p></div><div class="note-col" data-col><p><br></p></div></div><p><br></p>'); break;
      case "table": insertHtml('<table class="note-table" data-table><thead><tr><th><br></th><th><br></th><th><br></th></tr></thead><tbody><tr><td><br></td><td><br></td><td><br></td></tr><tr><td><br></td><td><br></td><td><br></td></tr></tbody></table><p><br></p>'); break;
      case "link": safeLink(); break;
      default:
        if (action.startsWith("pen-")) pen(action.slice(4));
        else return;
    }
    rememberSelection();
    changed();
  }

  function setDocument(id, body) {
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = null;
    noteId = id;
    savedRange = null;
    editor.innerHTML = ClassPingNotes.mdToHtml(body);
  }

  function setTheme(colors) {
    for (const [key, value] of Object.entries(colors)) {
      document.documentElement.style.setProperty(`--${key}`, value);
    }
  }

  editor.addEventListener("input", changed);
  editor.addEventListener("blur", () => { if (saveTimer) flush(); });
  document.addEventListener("selectionchange", rememberSelection);
  editor.addEventListener("keydown", (event) => {
    if ((event.metaKey || event.ctrlKey) && !event.altKey) {
      if (event.key.toLowerCase() === "s") { event.preventDefault(); flush(); }
      if (event.key.toLowerCase() === "b") { event.preventDefault(); command("bold"); }
      if (event.key.toLowerCase() === "i") { event.preventDefault(); command("italic"); }
      if (event.key.toLowerCase() === "u") { event.preventDefault(); command("underline"); }
    }
    if ((event.metaKey || event.ctrlKey) && event.altKey && /^[1-3]$/.test(event.key)) {
      event.preventDefault(); command(`h${event.key}`);
    }
  });
  editor.addEventListener("click", (event) => {
    const link = event.target.closest?.("a");
    if (link) event.preventDefault();
    const item = event.target.closest?.("li[data-checked]");
    if (item && event.offsetX < 16) {
      item.setAttribute("data-checked", item.getAttribute("data-checked") === "true" ? "false" : "true");
      changed();
    }
  });
  window.ClassPingEditor = { command, flush, request, setDocument, setTheme };
})();
