// Bundled conversion from ClassPing web lib/notes.ts (compiled with tsc).
// Students edit visually; Markdown remains the saved and synced format.
"use strict";
/**
 * Lecture notes, the data model and the markup dialect they're stored in.
 *
 * WHY MARKDOWN AND NOT HTML
 *
 * The editor is a `contentEditable`, so the live document is a DOM tree. What
 * gets *saved* is markdown, for three reasons that all matter here:
 *
 *   • Size. Notes are the first thing in this app whose length is up to the
 *     user, and they still cost storage per row in Supabase, so a compact
 *     encoding matters: `**bold**` costs 4 characters; `<strong></strong>` 17.
 *   • Safety. Storing HTML means one day rendering HTML that came back over
 *     the wire. Markdown is re-parsed into a DOM we build ourselves, escaping
 *     as we go, so a synced note can never inject markup.
 *   • Export. `.md` and `.txt` are the same file, and lib/pdf.ts wants lines
 *     of text with a style per line, which is what this parses to anyway.
 *
 * THE DIALECT
 *
 * Deliberately small, and mostly CommonMark. Two deviations, both because a
 * student writing lecture notes wants them and markdown has no spelling:
 *
 *   __text__   underline   (CommonMark reads this as bold; we already have **)
 *   ==text==   highlight   (the extension most editors settled on)
 *   [[red|text]]  coloured text (a pen name, never a shade, see NOTE_COLORS)
 *
 * And one block extension, for the side-by-side layout a wide desktop invites:
 *
 *   :::columns   open a two-column block
 *   :::col       start a column (the block holds as many as were typed)
 *   :::          close the block
 *
 * Each column is itself a run of this same dialect, so a bullet list can sit
 * next to a heading. On a phone the columns stack, so the note still reads.
 *
 * Everything else is what you'd guess: `#`/`##`/`###`, `-`, `1.`, `- [ ]`,
 * `>`, ``` fences, `` `code` ``, `[text](url)`.
 */
Object.defineProperty(exports, "__esModule", { value: true });
exports.NOTE_COLORS = exports.MAX_NOTES = exports.MAX_NOTE_CHARS = exports.CONFLICT_TITLE_PREFIX = void 0;
exports.conflictTitle = conflictTitle;
exports.notesSize = notesSize;
exports.fitsBudget = fitsBudget;
exports.normalizeNotes = normalizeNotes;
exports.mergeNotes = mergeNotes;
exports.dayKey = dayKey;
exports.dayLabel = dayLabel;
exports.stripMarkers = stripMarkers;
exports.noteTitle = noteTitle;
exports.notePreview = notePreview;
exports.noteText = noteText;
exports.safeHref = safeHref;
exports.inlineToHtml = inlineToHtml;
exports.parseBlocks = parseBlocks;
exports.mdToHtml = mdToHtml;
exports.noteColorOf = noteColorOf;
exports.htmlToMd = htmlToMd;
/**
 * Title given to the losing side of a simultaneous edit.
 *
 * When two devices write the same note at once, the server's version keeps the
 * original row and this device's unsent body is preserved as a *new, ordinary
 * note* carrying this prefix. Deliberately not a `conflict_of` column: a plain
 * note syncs, exports, restores and deletes through every path that already
 * exists, needs no schema change, and is visible to the student in the place
 * they already look for notes rather than behind a resolution UI they have to
 * discover. See the conflict handling in lib/store.tsx.
 */
exports.CONFLICT_TITLE_PREFIX = "Conflicted copy";
function conflictTitle(original) {
    const base = original.trim();
    return base ? `${exports.CONFLICT_TITLE_PREFIX}, ${base}` : exports.CONFLICT_TITLE_PREFIX;
}
/* ── budget ────────────────────────────────────────────────
   Notes now sync as individual Supabase rows, so the old whole-document 512KB
   ceiling and its per-account character budget are gone. A per-note sanity
   limit remains so an accidental paste cannot create a pathological row. */
/** Longest single note. A dense 90-minute lecture runs 4–6k characters. */
exports.MAX_NOTE_CHARS = 20_000;
/** Most notes we'll keep. Five classes × three a week × a 15-week term ≈ 225. */
exports.MAX_NOTES = 400;
/** Total characters across all notes, a per-user ceiling on note storage. */
/** Characters currently spent on notes. */
function notesSize(notes) {
    let n = 0;
    for (const note of notes)
        n += note.body.length + note.title.length;
    return n;
}
/**
 * Is there room for note `id` to become `nextBodyLength` characters?
 *
 * Asked before an edit is accepted, so it measures the *replacement* rather
 * than an addition, cutting a full note down is always allowed.
 */
function fitsBudget(notes, id, nextBodyLength) {
    void notes;
    void id;
    return nextBodyLength <= exports.MAX_NOTE_CHARS;
}
/* ── normalisation ─────────────────────────────────────────
   Read defensively: this array arrives from localStorage and from another
   device's document, either of which may have been written by a build that
   didn't have the field yet. */
function str(v, fallback = "") {
    return typeof v === "string" ? v : fallback;
}
function normalizeNotes(raw) {
    if (!Array.isArray(raw))
        return [];
    const out = [];
    for (const item of raw) {
        if (!item || typeof item !== "object")
            continue;
        const n = item;
        const id = str(n.id);
        // classId may be "", that is an Inbox note, not a malformed one. Only a
        // missing id makes a note unusable, because nothing can address it.
        if (!id)
            continue;
        const deletedAt = typeof n.deletedAt === "number" && n.deletedAt > 0 ? n.deletedAt : undefined;
        out.push({
            id,
            classId: str(n.classId),
            taskId: str(n.taskId) || undefined,
            date: str(n.date),
            title: str(n.title).slice(0, 200),
            body: str(n.body).slice(0, exports.MAX_NOTE_CHARS),
            updatedAt: typeof n.updatedAt === "number" ? n.updatedAt : 0,
            ...(deletedAt ? { deletedAt } : {}),
        });
        if (out.length >= exports.MAX_NOTES)
            break;
    }
    return out;
}
/**
 * Merge two note arrays, newest edit per id winning.
 *
 * Currently unwired: the Supabase migration made notes per-row and echoed via
 * Realtime, so there's no whole-document pull to reconcile (this was the store's
 * merge on that pull). Kept, tested and correct, for the planned offline-write
 * outbox (migration doc, Future enhancements), which will need exactly this.
 *
 * Replacing the array wholesale is wrong for notes: a lecture typed on the laptop
 * and a checkbox ticked on the phone are not in conflict, they're two notes, and
 * only one of them should move.
 *
 * A note absent from one side is kept, not deleted, a deletion that has to
 * beat an edit needs a tombstone, and losing a note is worse than keeping one
 * the user meant to bin. Deleting again is one tap; retyping a lecture isn't.
 */
function mergeNotes(a, b) {
    const byId = new Map();
    for (const note of a)
        byId.set(note.id, note);
    for (const note of b) {
        const mine = byId.get(note.id);
        if (!mine || note.updatedAt > mine.updatedAt)
            byId.set(note.id, note);
    }
    return [...byId.values()]
        .sort((x, y) => y.date.localeCompare(x.date) || y.updatedAt - x.updatedAt)
        .slice(0, exports.MAX_NOTES);
}
/** `YYYY-MM-DD` for a local date, the key notes are filed under. */
function dayKey(d) {
    const m = `${d.getMonth() + 1}`.padStart(2, "0");
    const day = `${d.getDate()}`.padStart(2, "0");
    return `${d.getFullYear()}-${m}-${day}`;
}
/** "Mon, Sep 8" for a `YYYY-MM-DD` key. Falls back to the raw key. */
function dayLabel(key, today = new Date()) {
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(key);
    if (!m)
        return key;
    const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
    if (Number.isNaN(d.getTime()))
        return key;
    if (dayKey(d) === dayKey(today))
        return "Today";
    const yesterday = new Date(today);
    yesterday.setDate(yesterday.getDate() - 1);
    if (dayKey(d) === dayKey(yesterday))
        return "Yesterday";
    return d.toLocaleDateString("en-US", {
        weekday: "short",
        month: "short",
        day: "numeric",
    });
}
/**
 * The pens the editor can write in.
 *
 * A note stores the *name* of the colour, never a shade: `[[red|late!]]`. The
 * hex lives in globals.css, one value per theme, because a red dark enough to
 * read on cream paper is unreadable on the dark theme's charcoal, and a note
 * written on a laptop in daylight is read on a phone at midnight.
 */
exports.NOTE_COLORS = [
    "red",
    "orange",
    "green",
    "blue",
    "purple",
];
/**
 * `[[name|text]]`. The `[[` can't be typed into a note by accident, escapeMd
 * escapes brackets in prose, so nothing a student writes turns coloured on
 * its own. Lazy body so a marker ends at its own `]]` rather than the last one
 * on the line, which is what lets two coloured runs share a line.
 */
const COLOR_MARKER = new RegExp(String.raw `\[\[(${exports.NOTE_COLORS.join("|")})\|([\s\S]*?)\]\]`, "g");
/** Drop block and inline markers, leaving readable text. */
function stripMarkers(line) {
    // A table's ruler row (`| --- | --- |`) is pure scaffolding; drop it whole.
    // Its cells' text should read as words, so its pipes become spaces.
    if (/^\s*\|/.test(line)) {
        if (isTableDelimiter(line))
            return "";
        return splitRow(line).join(" ").replace(COLOR_MARKER, "$2").trim();
    }
    return line
        .replace(/^\s{0,3}(#{1,3}\s+|>\s?|[-*]\s+\[[ xX]\]\s*|[-*]\s+|\d+\.\s+)/, "")
        .replace(/^```.*$/, "")
        // Column fences carry no text, a preview or a `.txt` export wants the words
        // inside the columns, never the `:::` scaffolding around them.
        .replace(/^:::(columns|col)?\s*$/, "")
        // A pen leaves the words behind, an export and a preview read the note,
        // not its colours.
        .replace(COLOR_MARKER, "$2")
        .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
        .replace(/(\*\*|__|==|`|\*)/g, "")
        .replace(/\\([\\*_=`[\]])/g, "$1");
}
/**
 * What to call a note in a list. The typed title if there is one, else the
 * first line of the body with its markers stripped, else "Untitled".
 */
function noteTitle(note) {
    const typed = note.title.trim();
    if (typed)
        return typed;
    for (const line of note.body.split("\n")) {
        const text = stripMarkers(line).trim();
        if (text)
            return text.slice(0, 80);
    }
    return "Untitled note";
}
/** A one-line preview of the body, everything after the line the title took. */
function notePreview(body, max = 120) {
    const lines = body.split("\n").map((l) => stripMarkers(l).trim());
    const first = lines.findIndex(Boolean);
    const text = (first === -1 ? [] : lines.slice(first + 1))
        .filter(Boolean)
        .join(" ")
        .trim();
    return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}
/** Plain text of the whole note, what `.txt` export and search read. */
function noteText(body) {
    return body
        .split("\n")
        .map((l) => stripMarkers(l))
        .join("\n");
}
/* ── markdown → HTML ───────────────────────────────────────
   The editor mounts this once per note; from then on the DOM is the live
   document and `htmlToMd` projects it back. */
const ESC = {
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
};
function escapeHtml(s) {
    return s.replace(/[&<>"]/g, (c) => ESC[c]);
}
/**
 * Only `http(s):` and `mailto:` survive. Everything else, `javascript:`
 * above all, is left as plain text, because this markdown may have arrived
 * from another device's document rather than from the person reading it.
 */
function safeHref(url) {
    const trimmed = url.trim();
    return /^(https?:\/\/|mailto:)/i.test(trimmed) ? trimmed : null;
}
/**
 * A stash slot in the text being transformed.
 *
 * U+0000 can't appear in the input, it isn't typeable and `htmlToMd` never
 * emits one, which makes it a placeholder no note content can collide with.
 * A printable sentinel could not promise that.
 */
const SLOT_OPEN = "\u0000";
const SLOT_CLOSE = "\u0001";
const SLOT_RE = /\u0000(\d+)\u0001/g;
/**
 * Inline markers → HTML, on already-escaped text.
 *
 * Two things are lifted out before the marker passes run and put back after:
 * backslash-escaped characters (`\*` is a literal asterisk, not emphasis) and
 * code spans (whose contents are literal, so `` `**x**` `` must survive). Both
 * would otherwise be re-read as markup by the very passes they escape.
 */
function inlineToHtml(escaped) {
    const stash = [];
    const keep = (html) => {
        stash.push(html);
        return `${SLOT_OPEN}${stash.length - 1}${SLOT_CLOSE}`;
    };
    let s = escaped
        .replace(/\\([\\*_=`[\]])/g, (_, ch) => keep(ch))
        .replace(/`([^`]+)`/g, (_, body) => keep(`<code>${body}</code>`));
    // Colour first: its body is left as text, so a link or a bold run inside a
    // coloured span is still parsed by the passes below. The name comes from a
    // fixed list, so nothing user-written reaches the attribute.
    s = s.replace(COLOR_MARKER, (_, name, body) => `<span data-note-color="${name}">${body}</span>`);
    // The line arrived escaped, so `url` already is: written as it stands, its
    // `&amp;` is one `&` to the browser. Escaping it a second time put
    // `&amp;amp;` in the attribute, so a link with a query opened the wrong
    // page, and every editor save grew its address by another `amp;`.
    s = s.replace(/\[([^\]]*)\]\(([^)\s]*)\)/g, (whole, text, url) => {
        const href = safeHref(url);
        return href
            ? `<a href="${href}" target="_blank" rel="noreferrer noopener">${text || href}</a>`
            : whole;
    });
    // Longest markers first: ** before *, so bold isn't read as two italics.
    s = s
        .replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>")
        .replace(/__([^_]+)__/g, "<u>$1</u>")
        .replace(/==([^=]+)==/g, "<mark>$1</mark>")
        .replace(/(^|[^*])\*([^*]+)\*/g, "$1<i>$2</i>");
    return s.replace(SLOT_RE, (_, i) => stash[Number(i)] ?? "");
}
/**
 * Split one pipe-table row into trimmed cells.
 *
 * The outer pipes are optional (`| a | b |` and `a | b` both parse), and a
 * literal pipe a student typed in a cell is escaped `\|`, so the split ignores
 * those and unescapes them back afterwards.
 */
function splitRow(line) {
    const inner = line.trim().replace(/^\|/, "").replace(/\|$/, "");
    return inner.split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, "|"));
}
/** Is this the `| --- | --- |` ruler that marks a real table's header? */
function isTableDelimiter(line) {
    const cells = splitRow(line);
    return cells.length > 0 && cells.every((c) => /^:?-{1,}:?$/.test(c));
}
/** Split markdown into line-level blocks. Exported for the tests. */
function parseBlocks(md) {
    const out = [];
    const lines = md.split("\n");
    let inFence = false;
    let fence = [];
    // Column-block collection. Runs alongside the fence state above: while a
    // `:::columns` block is open every line is a column's own content, gathered
    // raw and re-parsed once the block closes so each column is full dialect.
    let inCols = false;
    let colGroups = [];
    let colFence = false; // a fenced block *inside* a column, so its `:::` is inert
    const flushCols = () => {
        out.push({
            kind: "cols",
            text: "",
            columns: colGroups.map((g) => parseBlocks(g.join("\n"))),
        });
        inCols = false;
        colGroups = [];
        colFence = false;
    };
    // Table collection. A run of `|`-prefixed lines is a candidate table; it's
    // only *rendered* as one if its second line is the `| --- |` ruler. If it
    // isn't (a lone `|` line, a half-typed table), the buffered lines degrade to
    // plain paragraphs rather than vanishing.
    let tableBuf = [];
    const flushTable = () => {
        if (tableBuf.length === 0)
            return;
        const buf = tableBuf;
        tableBuf = [];
        if (buf.length >= 2 && isTableDelimiter(buf[1])) {
            const rows = [buf[0], ...buf.slice(2)].map(splitRow);
            out.push({ kind: "table", text: "", rows });
        }
        else {
            for (const l of buf)
                out.push({ kind: "p", text: l });
        }
    };
    for (const line of lines) {
        const trimmed = line.trim();
        if (inCols) {
            // A code fence inside a column swallows `:::col`/`:::` so code that
            // happens to contain them doesn't tear the column block apart.
            if (/^```/.test(trimmed)) {
                colFence = !colFence;
                if (colGroups.length === 0)
                    colGroups.push([]);
                colGroups[colGroups.length - 1].push(line);
                continue;
            }
            if (!colFence && trimmed === ":::col") {
                colGroups.push([]);
                continue;
            }
            if (!colFence && trimmed === ":::") {
                flushCols();
                continue;
            }
            if (colGroups.length === 0)
                colGroups.push([]);
            colGroups[colGroups.length - 1].push(line);
            continue;
        }
        if (/^```/.test(trimmed)) {
            flushTable();
            if (inFence) {
                out.push({ kind: "code", text: fence.join("\n") });
                fence = [];
                inFence = false;
            }
            else {
                inFence = true;
            }
            continue;
        }
        if (inFence) {
            fence.push(line);
            continue;
        }
        if (trimmed === ":::columns") {
            flushTable();
            inCols = true;
            colGroups = [];
            colFence = false;
            continue;
        }
        // A `|`-led line joins the current table candidate; anything else ends it.
        if (/^\s*\|/.test(line)) {
            tableBuf.push(line);
            continue;
        }
        flushTable();
        const heading = /^(#{1,3})\s+(.*)$/.exec(line);
        if (heading) {
            out.push({
                kind: `h${heading[1].length}`,
                text: heading[2],
            });
            continue;
        }
        const check = /^[-*]\s+\[([ xX])\]\s*(.*)$/.exec(line);
        if (check) {
            out.push({
                kind: "check",
                text: check[2],
                checked: check[1].toLowerCase() === "x",
            });
            continue;
        }
        const bullet = /^[-*]\s+(.*)$/.exec(line);
        if (bullet) {
            out.push({ kind: "ul", text: bullet[1] });
            continue;
        }
        const numbered = /^\d+\.\s+(.*)$/.exec(line);
        if (numbered) {
            out.push({ kind: "ol", text: numbered[1] });
            continue;
        }
        const quote = /^>\s?(.*)$/.exec(line);
        if (quote) {
            out.push({ kind: "quote", text: quote[1] });
            continue;
        }
        out.push({ kind: "p", text: line });
    }
    // A table candidate that ran to the end of the note is resolved the same way
    // a mid-note one is: a real table if it has its ruler, plain lines if not.
    flushTable();
    // An unterminated fence is still a code block, a student who typed ``` and
    // kept going shouldn't watch the rest of the lecture render as headings.
    if (inFence)
        out.push({ kind: "code", text: fence.join("\n") });
    // A column block left open (a stray `:::columns`, or one still being typed)
    // renders what it has rather than swallowing the rest of the note.
    if (inCols)
        flushCols();
    return out;
}
/** Render a run of blocks to HTML. The recursion point for column blocks. */
function renderBlocks(blocks) {
    const html = [];
    let list = null;
    const closeList = () => {
        if (list === "ol")
            html.push("</ol>");
        else if (list)
            html.push("</ul>");
        list = null;
    };
    for (const b of blocks) {
        const listKind = b.kind === "ul" || b.kind === "ol" || b.kind === "check" ? b.kind : null;
        if (!listKind)
            closeList();
        if (listKind) {
            if (list !== listKind) {
                closeList();
                if (listKind === "ol")
                    html.push("<ol>");
                else if (listKind === "check")
                    html.push('<ul data-checklist="">');
                else
                    html.push("<ul>");
                list = listKind;
            }
            const inner = inlineToHtml(escapeHtml(b.text)) || "<br>";
            html.push(listKind === "check"
                ? `<li data-checked="${b.checked ? "true" : "false"}">${inner}</li>`
                : `<li>${inner}</li>`);
            continue;
        }
        if (b.kind === "cols") {
            // Each column is a self-contained editable region. An empty column still
            // gets a paragraph so there's a line to type on when the block is fresh.
            // `data-col`/`data-cols` (not a class) so the node-stub tests and the
            // htmlToMd reader can both find the structure by attribute.
            const cols = (b.columns ?? [])
                .map((col) => `<div class="note-col" data-col>${renderBlocks(col) || "<p><br></p>"}</div>`)
                .join("");
            html.push(`<div class="note-cols" data-cols>${cols}</div>`);
            continue;
        }
        if (b.kind === "table") {
            const rows = b.rows ?? [];
            if (rows.length === 0)
                continue;
            // Every row is padded to the header's width so the grid is rectangular
            // even if a body row was left short, an empty cell is still typable.
            const cols = Math.max(...rows.map((r) => r.length), 1);
            const cell = (tag, text) => `<${tag}>${inlineToHtml(escapeHtml(text ?? "")) || "<br>"}</${tag}>`;
            const [header, ...body] = rows;
            const headHtml = `<thead><tr>${Array.from({ length: cols }, (_, i) => cell("th", header[i])).join("")}</tr></thead>`;
            const bodyHtml = body.length
                ? `<tbody>${body
                    .map((r) => `<tr>${Array.from({ length: cols }, (_, i) => cell("td", r[i])).join("")}</tr>`)
                    .join("")}</tbody>`
                : "";
            html.push(`<table class="note-table" data-table>${headHtml}${bodyHtml}</table>`);
            continue;
        }
        if (b.kind === "code") {
            html.push(`<pre>${escapeHtml(b.text)}</pre>`);
            continue;
        }
        const inner = inlineToHtml(escapeHtml(b.text)) || "<br>";
        if (b.kind === "quote")
            html.push(`<blockquote>${inner}</blockquote>`);
        else if (b.kind === "p")
            html.push(`<p>${inner}</p>`);
        else
            html.push(`<${b.kind}>${inner}</${b.kind}>`);
    }
    closeList();
    return html.join("");
}
/** Markdown → the HTML the editor edits. */
function mdToHtml(md) {
    return renderBlocks(parseBlocks(md)) || "<p><br></p>";
}
/* ── HTML → markdown ───────────────────────────────────────
   The editor's DOM is whatever the browser's editing commands produced, which
   differs between engines. This normalises it: anything unrecognised
   contributes its text and nothing else, so an unexpected wrapper degrades to
   plain content instead of corrupting the note. */
const NBSP = /\u00a0/g;
const ZWSP = /\u200b/g;
/** Does this element carry a highlight? */
function isHighlight(el) {
    if (el.tagName === "MARK")
        return true;
    const bg = el.style?.backgroundColor;
    return (!!bg && bg !== "transparent" && !/rgba\(0,\s*0,\s*0,\s*0\)/.test(bg));
}
/** Escape the characters that would otherwise be read back as markers. */
function escapeMd(text) {
    return text
        .replace(NBSP, " ")
        .replace(ZWSP, "")
        .replace(/([\\*_=`[\]])/g, "\\$1");
}
/**
 * The pen this element writes in, or null.
 *
 * Only the attribute counts. The editor normalises whatever its colour command
 * produced, a `<font color>`, a styled span, an engine-specific mix of both,
 * into `data-note-color` at the moment the command runs, so by the time a note
 * is serialised there is exactly one spelling to read. Colour that arrived some
 * other way (a paste from a web page, say) is dropped with the rest of that
 * page's styling, which is the same bargain every other tag here makes.
 */
function noteColorOf(el) {
    const name = el.getAttribute?.("data-note-color");
    return name && exports.NOTE_COLORS.includes(name)
        ? name
        : null;
}
function inlineToMd(node) {
    if (node.nodeType === 3 /* TEXT_NODE */) {
        return escapeMd(node.textContent ?? "");
    }
    if (node.nodeType !== 1 /* ELEMENT_NODE */)
        return "";
    const el = node;
    const inner = childrenToMd(el);
    const md = inlineTagToMd(el, inner);
    // A colour can sit on a span of its own or on an element some other command
    // already made, so the tag is serialised first and the pen wraps the result.
    const color = noteColorOf(el);
    if (!color || !md.trim())
        return md;
    // Markers are line-level: a coloured run holding a <br> is two coloured runs,
    // or neither line would parse back.
    return md
        .split("\n")
        .map((line) => (line.trim() ? `[[${color}|${line}]]` : line))
        .join("\n");
}
/** One element → markdown, given its children's markdown. */
function inlineTagToMd(el, inner) {
    switch (el.tagName) {
        case "BR":
            return "\n";
        case "B":
        case "STRONG":
            return inner.trim() ? `**${inner}**` : inner;
        case "I":
        case "EM":
            return inner.trim() ? `*${inner}*` : inner;
        case "U":
            return inner.trim() ? `__${inner}__` : inner;
        case "CODE":
            // Code spans are literal, so the escaping the text nodes just applied
            // has to come back off, `\*` inside backticks is two characters.
            return inner.trim() ? `\`${inner.replace(/\\(.)/g, "$1")}\`` : inner;
        case "A": {
            const safe = safeHref(el.getAttribute("href") ?? "");
            return safe ? `[${inner}](${safe})` : inner;
        }
        default:
            if (isHighlight(el))
                return inner.trim() ? `==${inner}==` : inner;
            return inner;
    }
}
function childrenToMd(el) {
    let out = "";
    for (const child of Array.from(el.childNodes))
        out += inlineToMd(child);
    return out;
}
const BLOCK_PREFIX = {
    H1: "# ",
    H2: "## ",
    H3: "### ",
    BLOCKQUOTE: "> ",
};
/**
 * One table cell → its markdown text: the inline dialect, on one line, with any
 * literal pipe escaped so it can't be read back as a column boundary.
 */
function cellToMd(cell) {
    return childrenToMd(cell).split("\n").join(" ").replace(/\|/g, "\\|").trim();
}
/**
 * Every `<tr>` under a table, header first, as arrays of cell markdown.
 *
 * Walks rather than `querySelectorAll` so the structural test-stub DOM, which
 * has `children` but no query methods, serialises tables too.
 */
function tableRows(table) {
    const rows = [];
    const visit = (node) => {
        for (const child of Array.from(node.children)) {
            if (child.tagName === "TR") {
                const cells = [];
                for (const c of Array.from(child.children)) {
                    if (c.tagName === "TH" || c.tagName === "TD")
                        cells.push(cellToMd(c));
                }
                rows.push(cells);
            }
            else {
                visit(child); // thead / tbody wrapper
            }
        }
    };
    visit(table);
    return rows;
}
/** The editor's DOM → markdown. */
function htmlToMd(root) {
    const lines = [];
    const pushBlock = (el, prefix = "") => {
        // A block can contain <br>s; each becomes its own line, keeping the prefix.
        const md = childrenToMd(el);
        /*
         * ...but a block that is *only* a <br> is one empty line, not two.
         *
         * `<p><br></p>` is what every engine writes for a blank line, and what
         * mdToHtml emits for one. Serialising it as "\n" and splitting on "\n"
         * yields two empty strings, so every blank line in a note gained a
         * companion each time the note was rendered and saved again, "one\n\ntwo"
         * became nine newlines after three round trips. Slow on the desktop
         * editor, which mounts once; immediate on the phone's reader, which round
         * trips the whole note to apply a highlight. Notes have a hard character
         * per-note limit, so left alone this eventually eats useful space.
         */
        const parts = md === "\n" ? [""] : md.split("\n");
        for (const part of parts)
            lines.push(prefix + part);
    };
    const walk = (parent) => {
        for (const node of Array.from(parent.childNodes)) {
            if (node.nodeType === 3 /* TEXT_NODE */) {
                const text = (node.textContent ?? "").replace(NBSP, " ");
                if (text.trim())
                    lines.push(escapeMd(text));
                continue;
            }
            if (node.nodeType !== 1 /* ELEMENT_NODE */)
                continue;
            const el = node;
            switch (el.tagName) {
                case "H1":
                case "H2":
                case "H3":
                case "BLOCKQUOTE":
                    pushBlock(el, BLOCK_PREFIX[el.tagName]);
                    break;
                case "PRE":
                    lines.push("```");
                    for (const l of (el.textContent ?? "").split("\n"))
                        lines.push(l);
                    lines.push("```");
                    break;
                case "TABLE": {
                    const rows = tableRows(el);
                    if (rows.length === 0)
                        break;
                    const cols = Math.max(...rows.map((r) => r.length), 1);
                    const pad = (r) => {
                        const c = [...r];
                        while (c.length < cols)
                            c.push("");
                        return c;
                    };
                    lines.push(`| ${pad(rows[0]).join(" | ")} |`);
                    lines.push(`| ${Array.from({ length: cols }, () => "---").join(" | ")} |`);
                    for (const r of rows.slice(1))
                        lines.push(`| ${pad(r).join(" | ")} |`);
                    break;
                }
                case "UL":
                case "OL": {
                    let n = 1;
                    const checklist = el.hasAttribute("data-checklist");
                    for (const child of Array.from(el.children)) {
                        if (child.tagName !== "LI")
                            continue;
                        const li = child;
                        const md = childrenToMd(li).split("\n").join(" ");
                        if (checklist) {
                            const done = li.getAttribute("data-checked") === "true";
                            lines.push(`- [${done ? "x" : " "}] ${md}`);
                        }
                        else if (el.tagName === "OL") {
                            lines.push(`${n++}. ${md}`);
                        }
                        else {
                            lines.push(`- ${md}`);
                        }
                    }
                    break;
                }
                case "DIV":
                    // The column block serialises back to its `:::` fences; every other
                    // DIV is just a paragraph the browser happened to wrap in a div.
                    if (el.hasAttribute("data-cols")) {
                        const cols = Array.from(el.children).filter((c) => c.hasAttribute("data-col"));
                        // A container the user emptied of its columns is no longer a column
                        // block, keep whatever text survived rather than emitting bare
                        // fences around nothing.
                        if (cols.length === 0) {
                            walk(el);
                            break;
                        }
                        lines.push(":::columns");
                        for (const col of cols) {
                            lines.push(":::col");
                            walk(col);
                        }
                        lines.push(":::");
                        break;
                    }
                    pushBlock(el);
                    break;
                case "P":
                    pushBlock(el);
                    break;
                case "BR":
                    lines.push("");
                    break;
                default:
                    // An unknown wrapper, walk into it rather than lose what's inside.
                    walk(el);
            }
        }
    };
    walk(root);
    // Trailing blank lines are an artefact of the editor always keeping an empty
    // paragraph at the end; without this they'd grow by one on every save.
    while (lines.length > 0 && lines[lines.length - 1].trim() === "")
        lines.pop();
    return lines.join("\n");
}
