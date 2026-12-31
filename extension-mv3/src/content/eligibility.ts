import { LIMITS, type ExtensionSettings } from "../shared/protocol";
import { isDomainInDisabledList } from "../shared/storage";
import type { TrackedEditor } from "./types";

export const CANDIDATE_SELECTOR =
  'textarea, input[type="text" i], input:not([type]), [contenteditable="true" i], [contenteditable=""], [contenteditable="plaintext-only" i]';

const everBeenPasswordInputs = new WeakSet<HTMLInputElement>();

export function markInputAsPasswordPermanent(el: HTMLInputElement): void {
  everBeenPasswordInputs.add(el);
}

export function isPasswordOrMaskedInput(el: HTMLInputElement): boolean {
  if (everBeenPasswordInputs.has(el)) return true;
  const attrType = (el.getAttribute("type") ?? "text").trim().toLowerCase() || "text";
  if (attrType === "password" || el.type === "password") {
    everBeenPasswordInputs.add(el);
    return true;
  }
  const textSecurity = window
    .getComputedStyle(el)
    .getPropertyValue("-webkit-text-security")
    .trim()
    .toLowerCase();
  if (textSecurity && textSecurity !== "none") {
    everBeenPasswordInputs.add(el);
    return true;
  }
  return false;
}

export function isSensitiveTextControl(el: HTMLInputElement | HTMLTextAreaElement): boolean {
  if (hasBlockedAutocomplete(el)) return true;
  const haystack = getElementHintHaystack(el);
  if (el instanceof HTMLInputElement) {
    if (isPasswordOrMaskedInput(el)) return true;
    return STRICT_SENSITIVE_INPUT_RE.test(haystack) || SENSITIVE_INPUT_SUBSTRING_RE.test(haystack);
  }
  return SENSITIVE_TEXTAREA_HINT_RE.test(haystack);
}

export function recordPasswordInputsInSubtree(root: ParentNode): void {
  if (
    root instanceof HTMLInputElement &&
    (root.type === "password" || root.getAttribute("type")?.toLowerCase() === "password")
  ) {
    everBeenPasswordInputs.add(root);
  }
  const pwds = root.querySelectorAll?.('input[type="password"]');
  if (!pwds) return;
  for (let i = 0; i < pwds.length; i++) {
    const inp = pwds[i];
    if (inp instanceof HTMLInputElement) {
      everBeenPasswordInputs.add(inp);
    }
  }
}

export function isLiveCheckingAllowed(settings: ExtensionSettings): boolean {
  return (
    settings.enabled &&
    settings.fieldScope !== "manual" &&
    !isDomainInDisabledList(window.location.hostname || "", settings.disabledDomains)
  );
}

const CODE_CONTAINER_SELECTOR = [
  ".monaco-editor", ".cm-editor", ".cm-content", ".CodeMirror", ".ace_editor",
  ".prism-live", ".ql-code-block-container", ".ql-code-block", ".xterm",
  ".xterm-helper-textarea", ".terminal", ".jp-CodeCell", ".jp-InputArea-editor",
  "colab-shaded-code", '[data-testid="code-editor"]', ".blob-code",
  ".react-code-text", "[data-mode-id]", "[data-lexical-code]",
  "pre", "code", "kbd", "samp",
].join(", ");

const KNOWN_CODE_LANG_VALUES = new Set([
  "js", "jsx", "ts", "tsx", "javascript", "typescript", "python", "py", "rust", "rs",
  "go", "golang", "java", "kotlin", "swift", "c", "cpp", "csharp", "cs", "php", "ruby",
  "sql", "json", "jsonc", "yaml", "yml", "toml", "xml", "html", "css", "scss", "less",
  "shell", "bash", "sh", "zsh", "powershell", "dockerfile", "graphql", "lua", "r", "dart",
]);

const BLOCKED_ARIA_ROLES = new Set([
  "searchbox", "combobox", "listbox", "spinbutton", "slider",
  "menubar", "menu", "tree", "grid", "code",
]);

const BLOCKED_INPUT_MODES = new Set([
  "numeric", "decimal", "tel", "email", "url", "none", "search",
]);

const BLOCKED_AUTOCOMPLETE_TOKENS = new Set([
  "current-password", "new-password", "one-time-code", "username", "nickname",
  "email", "impp", "url", "photo", "tel", "tel-country-code", "tel-national",
  "tel-area-code", "tel-local", "tel-extension", "cc-name", "cc-given-name",
  "cc-additional-name", "cc-family-name", "cc-number", "cc-exp", "cc-exp-month",
  "cc-exp-year", "cc-csc", "cc-type", "transaction-currency", "transaction-amount",
  "postal-code", "country", "country-name", "bday", "bday-day", "bday-month",
  "bday-year", "sex", "language", "name", "honorific-prefix", "given-name",
  "additional-name", "family-name", "honorific-suffix", "organization",
  "organization-title", "street-address", "address-line1", "address-line2",
  "address-line3", "address-level1", "address-level2", "address-level3", "address-level4",
]);

const EXPLICIT_CODE_FONT_FAMILIES = new Set([
  "ui-monospace", "sfmono-regular", "sf mono", "menlo", "monaco", "consolas",
  "liberation mono", "courier new", "courier", "fira code", "fira mono",
  "jetbrains mono", "source code pro", "roboto mono", "ubuntu mono",
  "cascadia code", "cascadia mono", "inconsolata", "hack",
]);

const EXCLUDED_SUBTREE_TAGS = new Set([
  "PRE", "CODE", "KBD", "SAMP", "SCRIPT", "STYLE", "NOSCRIPT", "SVG", "MATH",
]);

const STRICT_SENSITIVE_INPUT_RE =
  /(?:^|[^\p{L}\p{N}])(pass|password|passwd|pwd|sifre|şifre|parola|pin|otp|totp|2fa|mfa|token|secret|api[_-]?key|iban|tckn|tc[_-]?kimlik|kimlik|vergi|cvv|cvc|ccnum|cardnumber|username|user[_-]?name|userid|kullanici|kullanıcı|login|search|arama|ara|query|captcha)(?:$|[^\p{L}\p{N}])/iu;

const NON_PROSE_INPUT_TOKEN_RE =
  /(?:^|[^\p{L}\p{N}])(email|eposta|e-posta|mail|phone|telefon|tel|gsm|cep|url|website|link|href|domain|slug|handle|filter|filtre|coupon|kupon|promo|zip|postal|posta[_-]?kodu)(?:$|[^\p{L}\p{N}])/iu;

const SENSITIVE_INPUT_SUBSTRING_RE =
  /(password|passwd|sifre|şifre|parola|apikey|api_key|secretkey|creditcard|cardnumber|username|searchbox|totp|captcha)/i;

const SENSITIVE_TEXTAREA_HINT_RE =
  /(?:^|[^\p{L}\p{N}])(api[_-]?key|private[_-]?key|public[_-]?key|ssh[_-]?key|secret|token|recovery[_-]?code|mnemonic|seed[_-]?phrase|captcha|pgp)(?:$|[^\p{L}\p{N}])/iu;

const SUBJECT_OR_TITLE_ALLOW_RE =
  /(?:^|[^\p{L}\p{N}])(subject|subjectbox|konu|konusu|başlık|baslik|başlığı|basligi|title|headline|özet|ozet)(?:$|[^\p{L}\p{N}])|(subjectbox|post[_-]?title|thread[_-]?title|issue[_-]?title|pr[_-]?title|article[_-]?title|mail[_-]?subject)/iu;

const JOB_TITLE_EXCLUDE_RE =
  /(?:^|[^\p{L}\p{N}])(job[_-]?title|role[_-]?title|unvan|ünvan)(?:$|[^\p{L}\p{N}])/iu;

const CODE_TEXTAREA_HINT_RE =
  /(?:^|[^\p{L}\p{N}])(code|json|jsonc|yaml|yml|toml|sql|xml|css|scss|graphql|regex|regexp|script|snippet|config|dockerfile|crontab|terminal|console|shell)(?:$|[^\p{L}\p{N}])/iu;

const CODE_TEXTAREA_CLASS_RE =
  /(?:^|\s)(?:code[-_]?editor|code[-_]?input|code[-_]?textarea|sql[-_]?editor|json[-_]?editor|yaml[-_]?editor|ace_text-input|prism-editor)(?=$|\s)/i;

const MARKDOWN_PROSE_HINT_RE =
  /\b(markdown|yorum|comment|açıklama|aciklama|mesaj|message|yanıt|yanit|reply|body|post|tartışma|discussion|inceleme|review)\b|comment\[body\]|issue\[body\]|pull_request\[body\]/i;

const MARKDOWN_CODE_SPAN_RE = /```[\s\S]*?```|~~~[\s\S]*?~~~|`[^`\n]+`/g;

function getElementHintHaystack(el: HTMLElement): string {
  return [
    el.getAttribute("name") ?? "",
    el.id ?? "",
    el.getAttribute("placeholder") ?? "",
    el.getAttribute("aria-label") ?? "",
    el.getAttribute("data-testid") ?? "",
    el.getAttribute("title") ?? "",
  ]
    .filter(Boolean)
    .join(" ");
}

function hasBlockedAutocomplete(el: HTMLElement): boolean {
  const raw = el.getAttribute("autocomplete")?.trim().toLowerCase();
  if (!raw || raw === "on" || raw === "off") return false;
  for (const tok of raw.split(/\s+/)) {
    if (BLOCKED_AUTOCOMPLETE_TOKENS.has(tok) || tok.startsWith("cc-") || tok.startsWith("tel-")) {
      return true;
    }
  }
  return false;
}

function hasTypeaheadAriaAutocomplete(el: HTMLElement): boolean {
  const ariaAuto = el.getAttribute("aria-autocomplete")?.trim().toLowerCase();
  return ariaAuto === "list" || ariaAuto === "both" || ariaAuto === "inline";
}

function isInsideCodeContainer(el: HTMLElement): boolean {
  if (el.closest(CODE_CONTAINER_SELECTOR)) return true;
  const dataLang = el
    .closest("[data-language]")
    ?.getAttribute("data-language")
    ?.trim()
    .toLowerCase();
  return Boolean(dataLang && KNOWN_CODE_LANG_VALUES.has(dataLang));
}

/**
 * Honors explicit writing-assistant opt-outs (`data-gramm`, `data-lt-active`, `data-zmbk-ignore`).
 * Deliberately does NOT reject `spellcheck="false"`, because Gmail Compose, Slack, Notion,
 * Discord, and many SPAs set `spellcheck="false"` on rich editors to disable native squiggles.
 */
function hasPageExplicitOptOut(el: HTMLElement): boolean {
  return (
    el.getAttribute("data-gramm") === "false" ||
    el.getAttribute("data-gramm_editor") === "false" ||
    el.getAttribute("data-enable-grammarly") === "false" ||
    el.getAttribute("data-lt-active") === "false" ||
    el.getAttribute("data-zmbk-ignore") === "true" ||
    el.closest('[data-zmbk-ignore="true"]') !== null
  );
}

function isSubjectOrTitleInput(el: HTMLElement): boolean {
  const haystack = getElementHintHaystack(el);
  if (!haystack || JOB_TITLE_EXCLUDE_RE.test(haystack)) return false;
  return SUBJECT_OR_TITLE_ALLOW_RE.test(haystack);
}

function isMonospaceCodeTextarea(el: HTMLTextAreaElement): boolean {
  const hintHaystack = getElementHintHaystack(el);
  const className = typeof el.className === "string" ? el.className : "";
  if (MARKDOWN_PROSE_HINT_RE.test(`${hintHaystack} ${className}`)) return false;
  // Test semantic attributes (never raw Emotion/MUI `css-*` utility class names!)
  if (CODE_TEXTAREA_HINT_RE.test(hintHaystack) || CODE_TEXTAREA_CLASS_RE.test(className)) {
    return true;
  }

  const computed = window.getComputedStyle(el);
  const firstFamily = (computed.fontFamily || "")
    .split(",")[0]
    ?.trim()
    .replace(/^["']|["']$/g, "")
    .toLowerCase();
  if (!firstFamily) return false;
  if (EXPLICIT_CODE_FONT_FAMILIES.has(firstFamily)) return true;

  // Chrome's UA stylesheet defaults <textarea> to `font-family: monospace`,
  // so treat bare `"monospace"` as a code signal only when set explicitly inline.
  return firstFamily === "monospace" && el.style.fontFamily.toLowerCase().includes("monospace");
}

function hasMinimumEditorGeometry(el: HTMLElement, isSingleLineInput: boolean): boolean {
  const rect = el.getBoundingClientRect();
  const minW = isSingleLineInput ? LIMITS.MIN_INPUT_WIDTH_PX : LIMITS.MIN_EDITOR_WIDTH_PX;
  return rect.width >= minW && rect.height >= LIMITS.MIN_EDITOR_HEIGHT_PX;
}

export function isEligibleEditableRoot(
  el: HTMLElement,
  settings: ExtensionSettings,
  _trackedEditors?: ReadonlyMap<HTMLElement, TrackedEditor>
): boolean {
  if (!el.isConnected || !isLiveCheckingAllowed(settings)) return false;
  if (el.closest("#zmbk-assistant-root, [data-zmbk-mirror]")) return false;
  if (isInsideCodeContainer(el) || hasPageExplicitOptOut(el)) return false;

  if (
    el.getAttribute("aria-readonly") === "true" ||
    el.getAttribute("aria-disabled") === "true" ||
    el.closest("search") !== null
  ) {
    return false;
  }

  const role = el.getAttribute("role")?.trim().toLowerCase();
  if (role && BLOCKED_ARIA_ROLES.has(role)) return false;

  const inputMode = el.getAttribute("inputmode")?.trim().toLowerCase();
  if (inputMode && BLOCKED_INPUT_MODES.has(inputMode)) return false;

  if (hasBlockedAutocomplete(el)) return false;

  if (el instanceof HTMLInputElement) {
    if (el.readOnly || el.disabled || everBeenPasswordInputs.has(el)) return false;

    const attrType = (el.getAttribute("type") ?? "text").trim().toLowerCase() || "text";
    if (attrType === "password" || el.type === "password") {
      everBeenPasswordInputs.add(el);
      return false;
    }
    if (attrType !== "text") return false;

    if (
      hasTypeaheadAriaAutocomplete(el) ||
      el.hasAttribute("list") ||
      el.hasAttribute("pattern") ||
      (el.maxLength > 0 && el.maxLength < 25)
    ) {
      return false;
    }

    const haystack = getElementHintHaystack(el);
    if (STRICT_SENSITIVE_INPUT_RE.test(haystack) || SENSITIVE_INPUT_SUBSTRING_RE.test(haystack)) {
      return false;
    }

    const isSubjectOrTitle = isSubjectOrTitleInput(el);
    if (!isSubjectOrTitle) {
      if (
        el.getAttribute("autocorrect")?.trim().toLowerCase() === "off" ||
        el.getAttribute("autocapitalize")?.trim().toLowerCase() === "none" ||
        NON_PROSE_INPUT_TOKEN_RE.test(haystack)
      ) {
        return false;
      }
    }

    const textSecurity = window
      .getComputedStyle(el)
      .getPropertyValue("-webkit-text-security")
      .trim()
      .toLowerCase();
    if (textSecurity && textSecurity !== "none") {
      everBeenPasswordInputs.add(el);
      return false;
    }

    if (settings.fieldScope === "prose" && !isSubjectOrTitle) return false;
    return hasMinimumEditorGeometry(el, true);
  }

  if (el instanceof HTMLTextAreaElement) {
    if (el.readOnly || el.disabled || (el.maxLength > 0 && el.maxLength < 25)) return false;
    if (SENSITIVE_TEXTAREA_HINT_RE.test(getElementHintHaystack(el))) return false;
    if (isMonospaceCodeTextarea(el)) return false;
    return hasMinimumEditorGeometry(el, false);
  }

  if (el.isContentEditable) {
    const isSingleLineCe = el.getAttribute("aria-multiline")?.trim().toLowerCase() === "false";
    if (isSingleLineCe) {
      if (hasTypeaheadAriaAutocomplete(el)) return false;
      if (settings.fieldScope === "prose" && !isSubjectOrTitleInput(el)) {
        return false;
      }
    }
    return hasMinimumEditorGeometry(el, false);
  }

  return false;
}

/**
 * Checks whether an explicitly focused element is safe for a user-triggered command
 * (such as `Alt+Shift+D`), enforcing all password, sensitive-input, and code-editor exclusions
 * regardless of `fieldScope` (`prose` / `all-inputs` / `manual`).
 */
export function isSafeManualCommandTarget(el: HTMLElement): boolean {
  if (!el.isConnected) return false;
  if (el.closest("#zmbk-assistant-root, [data-zmbk-mirror]")) return false;
  if (isInsideCodeContainer(el) || hasPageExplicitOptOut(el)) return false;

  if (
    el.getAttribute("aria-readonly") === "true" ||
    el.getAttribute("aria-disabled") === "true" ||
    el.closest("search") !== null
  ) {
    return false;
  }

  const role = el.getAttribute("role")?.trim().toLowerCase();
  if (role && BLOCKED_ARIA_ROLES.has(role)) return false;

  const inputMode = el.getAttribute("inputmode")?.trim().toLowerCase();
  if (inputMode && BLOCKED_INPUT_MODES.has(inputMode)) return false;

  if (hasBlockedAutocomplete(el)) return false;

  if (el instanceof HTMLInputElement) {
    if (el.readOnly || el.disabled || isPasswordOrMaskedInput(el)) return false;
    const attrType = (el.getAttribute("type") ?? "text").trim().toLowerCase() || "text";
    if (attrType !== "text") return false;
    const haystack = getElementHintHaystack(el);
    if (STRICT_SENSITIVE_INPUT_RE.test(haystack) || SENSITIVE_INPUT_SUBSTRING_RE.test(haystack)) {
      return false;
    }
    if (!isSubjectOrTitleInput(el) && NON_PROSE_INPUT_TOKEN_RE.test(haystack)) {
      return false;
    }
    return true;
  }

  if (el instanceof HTMLTextAreaElement) {
    if (el.readOnly || el.disabled) return false;
    if (SENSITIVE_TEXTAREA_HINT_RE.test(getElementHintHaystack(el))) return false;
    if (isMonospaceCodeTextarea(el)) return false;
    return true;
  }

  if (el.isContentEditable) {
    return true;
  }

  return false;
}

export function findSafeManualEditableRoot(target: EventTarget | null): HTMLElement | null {
  let el: HTMLElement | null = null;
  if (target instanceof HTMLElement) {
    el = target;
  } else if (target instanceof Node && target.parentElement) {
    el = target.parentElement;
  }
  if (!el) return null;

  if (el instanceof HTMLInputElement && isPasswordOrMaskedInput(el)) {
    return null;
  }
  if (el.closest("#zmbk-assistant-root, [data-zmbk-mirror]")) return null;

  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return isSafeManualCommandTarget(el) ? el : null;
  }

  if (el.isContentEditable) {
    let cur: HTMLElement = el;
    while (cur.parentElement && cur.parentElement.isContentEditable) {
      cur = cur.parentElement;
    }
    return isSafeManualCommandTarget(cur) ? cur : null;
  }
  return null;
}

export function findEditableRoot(
  target: EventTarget | null,
  settings: ExtensionSettings,
  trackedEditors?: ReadonlyMap<HTMLElement, TrackedEditor>
): HTMLElement | null {
  let el: HTMLElement | null = null;
  if (target instanceof HTMLElement) {
    el = target;
  } else if (target instanceof Node && target.parentElement) {
    el = target.parentElement;
  }
  if (!el) return null;

  if (
    el instanceof HTMLInputElement &&
    (el.type === "password" || el.getAttribute("type")?.toLowerCase() === "password")
  ) {
    everBeenPasswordInputs.add(el);
    return null;
  }
  if (el.closest("#zmbk-assistant-root, [data-zmbk-mirror]")) return null;

  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return isEligibleEditableRoot(el, settings, trackedEditors) ? el : null;
  }

  if (el.isContentEditable) {
    let cur: HTMLElement = el;
    while (cur.parentElement && cur.parentElement.isContentEditable) {
      cur = cur.parentElement;
    }
    return isEligibleEditableRoot(cur, settings, trackedEditors) ? cur : null;
  }
  return null;
}

export function isExcludedRichSubtreeElement(el: Element): boolean {
  if (EXCLUDED_SUBTREE_TAGS.has(el.tagName)) return true;
  if (el.getAttribute("contenteditable")?.trim().toLowerCase() === "false") return true;
  if (
    el.getAttribute("data-gramm") === "false" ||
    el.getAttribute("data-zmbk-ignore") === "true"
  ) {
    return true;
  }
  return (
    el.classList.contains("hljs") ||
    el.classList.contains("ql-code-block") ||
    el.classList.contains("ql-code-block-container") ||
    el.classList.contains("cm-editor") ||
    el.classList.contains("monaco-editor") ||
    el.hasAttribute("data-lexical-code")
  );
}

/** Layer 4: Fast syntax heuristic to avoid flagging pasted JSON, PEM keys, XML, SQL, or source code. */
export function looksLikeRawCodeOrStructuredData(raw: string): boolean {
  const trimmed = raw.trim();
  if (trimmed.length < 24) return false;

  if (
    trimmed.startsWith("-----BEGIN ") ||
    trimmed.startsWith("#!/") ||
    trimmed.startsWith("<?xml") ||
    trimmed.startsWith("<!DOCTYPE")
  ) {
    return true;
  }

  if (
    ((trimmed.startsWith("{") && trimmed.endsWith("}")) ||
      (trimmed.startsWith("[") && trimmed.endsWith("]"))) &&
    /":\s*["[{0-9tfn]/.test(trimmed)
  ) {
    return true;
  }

  let syntaxSymbols = 0;
  let nonSpace = 0;
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed.charCodeAt(i);
    if (ch <= 32) continue;
    nonSpace++;
    if (ch === 123 || ch === 125 || ch === 59 || ch === 60 || ch === 62 || ch === 96) {
      syntaxSymbols++;
    }
  }
  if (nonSpace >= 30 && syntaxSymbols / nonSpace >= 0.075) return true;

  let codePatterns = 0;
  if (/\b(const|let|var|function|return|import|export|interface|struct|impl)\s+[A-Za-z_$]/.test(trimmed)) {
    codePatterns++;
  }
  if (/=>|===|!==|::|\$\(/.test(trimmed)) codePatterns++;
  if (/<\/[a-zA-Z][\w-]*>/.test(trimmed)) codePatterns++;
  if (/\bSELECT\s+.+\s+FROM\s+/i.test(trimmed)) codePatterns += 2;
  return codePatterns >= 2;
}

export function maskMarkdownCodeSpansPreservingOffsets(text: string): {
  masked: string;
  didMask: boolean;
} {
  if (!text.includes("`") && !text.includes("~~~")) {
    return { masked: text, didMask: false };
  }
  let didMask = false;
  const masked = text.replace(MARKDOWN_CODE_SPAN_RE, (match) => {
    didMask = true;
    let out = "";
    for (let i = 0; i < match.length; i++) {
      const c = match[i];
      out += c === "\n" || c === "\r" ? c : " ";
    }
    return out;
  });
  return { masked, didMask };
}
