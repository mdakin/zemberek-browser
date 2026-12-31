import type { ResolvedUiLanguage, UiLanguageOption } from "./protocol";

const TR_MESSAGES = {
  appTitle: "Zemberek Türkçe Asistan",
  optionsPageTitle: "Zemberek Ayarları",
  optionsHeading: "Zemberek Eklenti Ayarları",

  openSettingsAria: "Eklenti ayarlarını aç",
  settingsTitle: "Ayarlar",
  openSidePanelAria: "Yan panelde aç",
  openSidePanelTitle: "Yan Panelde Aç",

  popupPlaceholder: "Metni buraya yazın veya yapıştırın…",
  popupLongDraftPlaceholder: "Uzun taslak Yan Panelde kayıtlı ({max}+ karakter)…",
  sidePanelPlaceholder: "Metninizi buraya yazın veya yapıştırın…",

  charBarToolbarAria: "Türkçe harfler",
  toggleCharBarAria: "Türkçe harf çubuğunu göster veya gizle",
  toggleCharBarTitle: "Türkçe Harfler (ç ğ ı ö ş ü)",
  charBarShiftAria: "Büyük harf modu",
  charBarShiftTitle: "Büyük / küçük harf (Ç Ğ İ Ö Ş Ü)",

  btnNormalize: "Düzelt",
  btnDeasciify: "Deasciify",
  btnCheck: "Denetle",
  btnAnalyze: "Çözümle",
  btnApply: "Uygula",
  btnAdd: "Ekle",
  removeTitle: "Kaldır",

  copyAria: "Metni panoya kopyala",
  copyTitle: "Kopyala",
  copied: "Kopyalandı",
  copyFailed: "Kopyalanamadı",

  undoAria: "Son düzeltmeyi geri al",
  undoTitle: "Geri Al",

  clearAria: "Metni temizle",
  clearTitle: "Temizle",

  siteActiveSwitch: "Bu sitede aktif",
  inPageActiveSwitch: "Sayfa içi denetim aktif",
  popupAutoTypingLabel: "Yazarken düzelt",
  popupAutoTypingOff: "Kapalı",
  popupAutoTypingDeasc: "Deasciify (ç ğ ı ö ş ü)",
  popupAutoTypingBoth: "Deasciify + Yazım",

  advancedLabel: "Gelişmiş:",
  spIssuesHeading: "Bulunan Öneriler",
  spIssuesIdle: "Henüz denetim çalıştırılmadı.",
  spMorphHeading: "Biçimbilimsel Çözümleme",
  spMorphIdle: 'Çözümleme görmek için "Çözümle" düğmesine tıklayın.',
  spSkippedNonTurkish: "Metin Türkçe olarak algılanmadığı için öneri gösterilmedi.",
  spNoIssuesFound: "Yazım veya ek hatası bulunamadı.",
  spIssueCountOne: "1 öneri",
  spIssueCountMany: "{count} öneri",
  spShowMore: "Daha Fazla Göster (+{step} / toplam {total})",
  spSelectedWordCount: "Seçim: {count} sözcük",
  spLimitExceeded: "Sınır aşıldı",
  maxCharsBadge: "En fazla {max} karakter",
  spOversizeTextError:
    "Metin çok uzun ({current} karakter). Tek seferde en fazla {max} karakter işlenebilir.",
  spOversizeAnalyzeError:
    "Çözümle en fazla {max} karakter üzerinde çalışır (şu an {current} karakter). Metni kısaltın veya çözümlemek istediğiniz cümleyi seçip tekrar tıklayın.",
  spNormalizedDone: "Düzeltildi",
  spDeasciifiedDone: "Tamamlandı",

  optUiLangLabel: "Arayüz Dili",
  optUiLangAuto: "Otomatik (Tarayıcı Dili)",
  optUiLangHint:
    "Açılır pencere, yan panel, öneri kartı ve sağ tık menüsü dilini belirler.",

  optFieldScopeLabel: "Denetlenecek Metin Alanları",
  optFieldScopeProse: "Çok Satırlı Yazılar ve Konu/Başlık Satırları (Önerilen)",
  optFieldScopeAllInputs: "Tüm Uygun Metin Kutuları (Şifre ve Özel Alanlar Hariç)",
  optFieldScopeManual: "Yalnız Sağ Tık ve Yan Panel (Otomatik Alt Çizgi Yok)",
  optFieldScopeHint:
    "Şifre, e-posta, telefon, arama, doğrulama kodu ve kod editörleri her zaman otomatik dışlanır.",

  optAutoTypingLabel: "Yazarken Otomatik Düzeltme",
  optAutoTypingOff: "Kapalı (Varsayılan — Yalnız Alt Çizgi)",
  optAutoTypingDeasc: "Türkçe Karakter Tamamla (İngilizce Klavye / Deasciify)",
  optAutoTypingBoth: "Türkçe Karakter + Yüksek Güvenli Yazım Hataları",
  optAutoTypingHint:
    "Boşluk veya noktalama tuşuna basıldığında sözcüğü tamamlar. Backspace veya Ctrl+Z ile geri aldığınız sözcük tekrar değiştirilmez.",

  optCircumflexLabel: "Şapkalı Harf (â / î / û)",
  optCircumflexDisambig: "Yalnız Anlam Ayırıcı (hala → hâlâ, kar → kâr)",
  optCircumflexNone: "Ekleme",
  optCircumflexFull: "Tam TDK",
  optCircumflexHint: "Deasciify işlemi sırasında düzeltme işareti tercihini belirler.",

  optIgnoreNonTr: "Türkçe olmayan (İngilizce vb.) metinlerde öneri gösterme",
  optSuppressNative:
    "Zemberek aktifken tarayıcının çakışan yazım çizgilerini gizle",

  optDictLabel: "Özel Sözlük",
  optDictHint:
    "Eklediğiniz özel isim ve terimler tüm Türkçe çekim ekleriyle birlikte tanınır.",
  optDictPlaceholder: "Örn: Gökbörü, kankitap…",
  optRemoveWordAria: "{word} kelimesini kaldır",

  optDomainsLabel: "Devre Dışı Siteler",
  optDomainsHint: "Sayfa içi otomatik yazım denetiminin duraklatılacağı alan adları.",
  optDomainsPlaceholder: "Örn: github.com, localhost…",
  optRemoveDomainAria: "{domain} alan adını kaldır",

  optSaved: "Ayarlar kaydedildi",
  optWordRemoved: '"{word}" özel sözlükten kaldırıldı',
  optDomainReenabled: '"{domain}" yeniden etkinleştirildi',
  optInvalidWord:
    "Geçersiz giriş: boşluksuz tek bir kelime girin (en fazla {max} karakter)",
  optWordAdded: '"{word}" özel sözlüğe eklendi',
  optDictLimitReached: "Özel sözlük sınırı dolu veya kelime eklenemedi",
  optInvalidDomain: "Geçersiz alan adı: örn. github.com şeklinde girin",
  optDomainAlreadyListed: '"{domain}" zaten listede',
  optDomainLimitReached: "En fazla {max} site eklenebilir",
  optDomainPaused: '"{domain}" için denetim duraklatıldı',

  cardCatSpelling: "Yazım Denetimi",
  cardCatClitic: "Ek / Ayrı-Bitişik Yazım",
  cardCatDeasc: "Türkçe Karakter / Günlük Dil",
  cardAnalyzing: "Çözümleniyor…",
  cardIgnore: "Yoksay",
  cardAddDict: "Sözlüğe Ekle",
  cardFixAll: "Tümünü Düzelt",

  ctxNormalize: "Düzelt",
  ctxDeasciify: "Türkçe Karakterleri Tamamla (Deasciify)",
  ctxInspectSidePanel: "Yan Panelde İncele",
  ctxOpenSidePanel: "Zemberek Yan Panelini Aç",
  toastCopiedToClipboard: "Sonuç panoya kopyalandı",
  toastNoChangesNeeded: "Değişiklik gerekmedi",
  workerTooLongMax: "Metin çok uzun (en fazla {max} karakter işlenebilir).",
  workerWasmCapExceeded: "Metin çok uzun (64 KB Wasm sınırı aşıldı).",
} as const;

export type MessageKey = keyof typeof TR_MESSAGES;

const EN_MESSAGES: Record<MessageKey, string> = {
  appTitle: "Zemberek Turkish Assistant",
  optionsPageTitle: "Zemberek Settings",
  optionsHeading: "Zemberek Extension Settings",

  openSettingsAria: "Open extension settings",
  settingsTitle: "Settings",
  openSidePanelAria: "Open in side panel",
  openSidePanelTitle: "Open in Side Panel",

  popupPlaceholder: "Type or paste Turkish text here…",
  popupLongDraftPlaceholder: "Long draft saved in Side Panel ({max}+ characters)…",
  sidePanelPlaceholder: "Type or paste your Turkish text here…",

  charBarToolbarAria: "Turkish characters",
  toggleCharBarAria: "Show or hide Turkish character bar",
  toggleCharBarTitle: "Turkish Characters (ç ğ ı ö ş ü)",
  charBarShiftAria: "Uppercase mode",
  charBarShiftTitle: "Uppercase / lowercase (Ç Ğ İ Ö Ş Ü)",

  btnNormalize: "Correct",
  btnDeasciify: "Deasciify",
  btnCheck: "Check",
  btnAnalyze: "Analyze",
  btnApply: "Apply",
  btnAdd: "Add",
  removeTitle: "Remove",

  copyAria: "Copy text to clipboard",
  copyTitle: "Copy",
  copied: "Copied",
  copyFailed: "Copy failed",

  undoAria: "Undo last correction",
  undoTitle: "Undo",

  clearAria: "Clear text",
  clearTitle: "Clear",

  siteActiveSwitch: "Active on this site",
  inPageActiveSwitch: "In-page checking active",
  popupAutoTypingLabel: "While typing",
  popupAutoTypingOff: "Off",
  popupAutoTypingDeasc: "Deasciify (ç ğ ı ö ş ü)",
  popupAutoTypingBoth: "Deasciify + Typos",

  advancedLabel: "Advanced:",
  spIssuesHeading: "Suggestions",
  spIssuesIdle: "No check has been run yet.",
  spMorphHeading: "Morphological Analysis",
  spMorphIdle: 'Click "Analyze" to view morphological breakdown.',
  spSkippedNonTurkish:
    "No suggestions shown because the text was not detected as Turkish.",
  spNoIssuesFound: "No spelling or clitic issues found.",
  spIssueCountOne: "1 suggestion",
  spIssueCountMany: "{count} suggestions",
  spShowMore: "Show More (+{step} / {total} total)",
  spSelectedWordCount: "Selection: {count} words",
  spLimitExceeded: "Limit exceeded",
  maxCharsBadge: "Maximum {max} characters",
  spOversizeTextError:
    "Text is too long ({current} characters). Up to {max} characters can be processed at once.",
  spOversizeAnalyzeError:
    "Analyze supports up to {max} characters at a time (currently {current} characters). Shorten the text or select a sentence and click again.",
  spNormalizedDone: "Corrected",
  spDeasciifiedDone: "Completed",

  optUiLangLabel: "Interface Language",
  optUiLangAuto: "Auto (Browser Language)",
  optUiLangHint:
    "Sets the display language for the popup, side panel, suggestion card, and context menu.",

  optFieldScopeLabel: "Checked Text Fields",
  optFieldScopeProse: "Multi-line Prose and Subject/Title Lines (Recommended)",
  optFieldScopeAllInputs: "All Eligible Text Inputs (Excludes Passwords & Sensitive Fields)",
  optFieldScopeManual: "Right-Click & Side Panel Only (No Automatic Underlines)",
  optFieldScopeHint:
    "Password, email, phone, search, verification code, and code editor fields are always excluded automatically.",

  optAutoTypingLabel: "Auto-Correct While Typing",
  optAutoTypingOff: "Off (Default — Underlines Only)",
  optAutoTypingDeasc: "Restore Turkish Characters (US Keyboard / Deasciify)",
  optAutoTypingBoth: "Turkish Characters + High-Confidence Typos",
  optAutoTypingHint:
    "Applies on Space or punctuation. Reverting a word with Backspace or Ctrl+Z prevents it from being changed again.",

  optCircumflexLabel: "Circumflex Accent (â / î / û)",
  optCircumflexDisambig: "Disambiguation Only (hala → hâlâ, kar → kâr)",
  optCircumflexNone: "Do Not Add",
  optCircumflexFull: "Full TDK Rules",
  optCircumflexHint: "Controls circumflex restoration during Deasciify.",

  optIgnoreNonTr: "Hide suggestions on non-Turkish (e.g. English) text",
  optSuppressNative:
    "Hide overlapping native browser spellcheck underlines when Zemberek is active",

  optDictLabel: "Custom Dictionary",
  optDictHint:
    "Proper nouns and terms you add are recognized together with all Turkish suffixes.",
  optDictPlaceholder: "e.g. Gökbörü, kankitap…",
  optRemoveWordAria: 'Remove word "{word}"',

  optDomainsLabel: "Disabled Sites",
  optDomainsHint: "Domains where automatic in-page spellchecking is paused.",
  optDomainsPlaceholder: "e.g. github.com, localhost…",
  optRemoveDomainAria: 'Remove domain "{domain}"',

  optSaved: "Settings saved",
  optWordRemoved: 'Removed "{word}" from custom dictionary',
  optDomainReenabled: 'Re-enabled "{domain}"',
  optInvalidWord:
    "Invalid entry: enter a single word without spaces (up to {max} characters)",
  optWordAdded: 'Added "{word}" to custom dictionary',
  optDictLimitReached: "Custom dictionary limit reached or word could not be added",
  optInvalidDomain: "Invalid domain: enter a hostname such as github.com",
  optDomainAlreadyListed: '"{domain}" is already in the list',
  optDomainLimitReached: "Up to {max} sites can be added",
  optDomainPaused: 'Paused checking on "{domain}"',

  cardCatSpelling: "Spelling",
  cardCatClitic: "Clitic / Spacing",
  cardCatDeasc: "Diacritics / Informal",
  cardAnalyzing: "Analyzing…",
  cardIgnore: "Ignore",
  cardAddDict: "Add to Dictionary",
  cardFixAll: "Fix All",

  ctxNormalize: "Correct Turkish Text",
  ctxDeasciify: "Restore Turkish Characters (Deasciify)",
  ctxInspectSidePanel: "Inspect in Side Panel",
  ctxOpenSidePanel: "Open Zemberek Side Panel",
  toastCopiedToClipboard: "Result copied to clipboard",
  toastNoChangesNeeded: "No changes needed",
  workerTooLongMax: "Text is too long (up to {max} characters can be processed).",
  workerWasmCapExceeded: "Text is too long (exceeded 64 KB Wasm buffer limit).",
};

const TABLES: Record<ResolvedUiLanguage, Record<MessageKey, string>> = {
  tr: TR_MESSAGES,
  en: EN_MESSAGES,
};

export function resolveUiLanguage(pref: UiLanguageOption = "auto"): ResolvedUiLanguage {
  if (pref === "tr" || pref === "en") {
    return pref;
  }
  let raw = "";
  try {
    if (typeof chrome !== "undefined" && typeof chrome.i18n?.getUILanguage === "function") {
      raw = chrome.i18n.getUILanguage();
    }
  } catch {
    raw = "";
  }
  if (!raw && typeof navigator !== "undefined" && typeof navigator.language === "string") {
    raw = navigator.language;
  }
  return raw.trim().toLowerCase().startsWith("tr") ? "tr" : "en";
}

export function formatLocaleNumber(n: number, lang: ResolvedUiLanguage): string {
  return n.toLocaleString(lang === "tr" ? "tr-TR" : "en-US");
}

export function t(
  lang: ResolvedUiLanguage,
  key: MessageKey,
  vars?: Readonly<Record<string, string | number>>
): string {
  const template = TABLES[lang][key] ?? TR_MESSAGES[key];
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (_match, name: string) =>
    Object.prototype.hasOwnProperty.call(vars, name) ? String(vars[name]) : `{${name}}`
  );
}

export function applyDocumentTranslations(doc: Document, lang: ResolvedUiLanguage): void {
  if (doc.documentElement) {
    doc.documentElement.lang = lang;
  }

  for (const el of doc.querySelectorAll<HTMLElement>("[data-i18n]")) {
    const key = el.dataset.i18n as MessageKey | undefined;
    if (key && key in TR_MESSAGES) {
      el.textContent = t(lang, key);
    }
  }

  for (const el of doc.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(
    "[data-i18n-placeholder]"
  )) {
    const key = el.dataset.i18nPlaceholder as MessageKey | undefined;
    if (key && key in TR_MESSAGES) {
      el.placeholder = t(lang, key);
    }
  }

  for (const el of doc.querySelectorAll<HTMLElement>("[data-i18n-title]")) {
    const key = el.dataset.i18nTitle as MessageKey | undefined;
    if (key && key in TR_MESSAGES) {
      el.setAttribute("title", t(lang, key));
    }
  }

  for (const el of doc.querySelectorAll<HTMLElement>("[data-i18n-aria-label]")) {
    const key = el.dataset.i18nAriaLabel as MessageKey | undefined;
    if (key && key in TR_MESSAGES) {
      el.setAttribute("aria-label", t(lang, key));
    }
  }
}
