//! Modern 2023–2026 TDK orthography, Three-Tier circumflex policy, non-TDK `Ext` filtering,
//! proper-noun `I/İ/ı/i` hygiene, and 0-frequency archaic ghost-collision guards shared
//! across `zemberek-spell`, `zemberek-deasc`, `zemberek-norm`, and `zemberek-wasm`.

use alloc::string::String;
use zemberek_core::{PrimaryPos, RootAttrMask, RootAttribute, SecondaryPos, TurkishAlphabet};
use zemberek_pack::stem_trie::EntryBridgeView;
use crate::analysis::{CaseType, SingleAnalysis, WordAnalysisSurfaceFormatter};
use crate::analyzer::AnalyzerScratch;
use crate::dynamic::DynamicStemTrie;
use crate::lexicon::LexiconGraph;
use crate::morphology::TurkishMorphology;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrthographyRewriteKind {
    LexicalSpelling,
    SplitMerge,
}

pub const TDK_OBSOLETE_CIRCUMFLEX_LEMMAS: &[&str] = &[
    "Allahüâlem", "Aramîce", "Azerîce", "Babıâli", "Celâlî", "Eflâk", "Flâmanca", "Guatemalâlı",
    "Hamî", "Mevlevîhane", "Musevî", "Nasranî", "Nusayrî", "Sünnî", "Süryanîce", "abadî", "abanî",
    "abidevî", "acemkürdî", "adalî", "ahlâtıerbaa", "aklî", "alelâcayip", "alelâde", "alelâdelik",
    "alenî", "aleykümselâm", "anîde", "aslî", "aşarî", "bayatîaraban", "bayatîbuselik", "bağdadî",
    "bedevî", "bedihî", "bektaşîkavuğu", "belâ", "belâgat", "berrî", "beyzî", "bismillâh",
    "bîçare", "celâdet", "celâl", "celâllenmek", "cismanî", "cühelâ", "ekselâns", "evlâ",
    "evlâdiyelik", "evlâdüıyal", "evlât", "ezanî", "fahrî", "fanilâ", "farazî", "fağfurî",
    "fedaî", "fellâh", "felâh", "felâket", "felâketzede", "fenafillâh", "ferahî", "fevkalâde",
    "fevkanî", "fevrî", "filotillâ", "filâman", "filântrop", "filâriz", "filârmoni", "filârmonik",
    "firarî", "fisebilillâh", "fizikî", "flâma", "flâmangiller", "flâmingo", "flândra", "flânel",
    "flâvta", "flâş", "flâşör", "fulâr", "fuzulî", "fülûs", "fındıkî", "fıtrî", "galvanoplâsti",
    "galâksi", "garamî", "garbî", "garpkârî", "gastrulâ", "gayriahlâkî", "gayriciddî",
    "gayriihtiyarî", "gayriinsanî", "gayriiradî", "gayrikanunî", "gayrinizamî", "gayrisıhhî",
    "gayritabiî", "gayrişahsî", "gerillâ", "gilâburu", "glâdyatör", "glâse", "glâsyolog",
    "glâsyoloji", "glâyöl", "gulyabanî", "gulâş", "güllâbi", "güllâç", "gümüşî", "hakikî",
    "halkavî", "halâs", "halâskâr", "halâvet", "hamasî", "harabatî", "harekî", "harikulâde",
    "hasbetenlillâh", "hasbî", "hasbıhâl", "havarî", "havaî", "haydarî", "hayvanî", "hazarî",
    "helezonî", "helâ", "helâk", "helâl", "helâlleşmek", "helâlzade", "hendesî", "hercaî",
    "hesabî", "heyelân", "heyulâ", "hicrî", "hilâf", "hilâfet", "hilâl", "horasanî", "hulâsa",
    "hulâsaten", "hususî", "hâdisat", "hâdise", "hâsıla", "hâsılat", "hâsılı", "hâsılıkelâm",
    "hükmî", "hüseynî", "hüsnütelâkki", "hırpanî", "ibdaî", "iblâğ", "idadî", "idarî", "iflâh",
    "iflâs", "ihlâl", "ihlâs", "ihtilâf", "ihtilâl", "ihtilâm", "ihtilâs", "ihtilât", "ihtilâç",
    "ihtiyarî", "ihtiyatî", "ihzarî", "illâ", "illâki", "illâllah", "iltihabî", "iltisakî",
    "iltizamî", "ilâ", "ilâh", "ilâhe", "ilâhiyat", "ilâhî", "ilâm", "ilân", "ilânen", "ilânıaşk",
    "ilâve", "ilâveten", "ilâç", "imalât", "imalâthane", "imlâ", "indifaî", "indî", "infilâk",
    "inhilâl", "inkılâp", "insirafî", "insiyakî", "intanî", "inzibatî", "iptidaî", "iptilâ",
    "iradî", "irticaî", "iskalârya", "iskarpelâ", "istidlâl", "istihlâk", "istiklâl", "istilâ",
    "istimlâk", "istisnaî", "itibarî", "itilâ", "itilâf", "itlâf", "izafî", "izmihlâl",
    "izolâsyon", "izolâtör", "içtimaî", "kalevî", "kalubelâ", "kamuflâj", "kandelâ",
    "kanunuesasî", "kanunî", "kapelâ", "kapitülâsyon", "karakuşî", "karalâhana", "karamelâ",
    "kastî", "katî", "kavelâ", "kekâ", "kelâm", "kelâmıkibar", "kemanî", "kiklâ", "kimyevî",
    "kimyonî", "kitabî", "kloroplâst", "klâkson", "klân", "klâpa", "klâs", "klâsik", "klâsisizm",
    "klâsman", "klâsör", "klâvsen", "klâvye", "kolâj", "kompilâsyon", "kontrgerillâ", "kontrplâk",
    "korelâsyon", "kromoplâst", "kurşunî", "kutsî", "kuzgunî", "küheylân", "küllî", "külâh",
    "kürdî", "kürevî", "kılâde", "kırmızılâhana", "kısmî", "kıyasî", "lafzî", "lahurî", "lahutî",
    "laubalî", "leylâk", "leylâkî", "leylî", "limonî", "lökoplâst", "maddî", "maderşahî",
    "mahlâs", "mahrutî", "mahsulât", "makferlân", "malî", "mamulât", "manevî", "manipülâsyon",
    "manipülâtör", "manivelâ", "mantıkî", "marazî", "marmelât", "maî", "meblâğ", "mecazî",
    "meccanî", "medenî", "mehdî", "melâs", "merlânos", "meselâ", "meslekî", "mesnevî",
    "mevhibeiilâhiye", "mevlâ", "mevziî", "meçhulât", "meşrutî", "midevî", "milâdî", "milât",
    "mimarî", "mizahî", "modelâj", "modülâsyon", "morulâ", "muallâk", "muamelât", "mugalâta",
    "muhayyerkürdî", "mulâj", "musikâr", "mutallâka", "muğlâk", "mübalâğa", "mücellâ",
    "müddeiumumî", "mülkî", "müptelâ", "mütalâa", "müştemilât", "mıknatısî", "nazarî", "nebatî",
    "nebevî", "nefsanî", "neharî", "neoplâzma", "neuzübillâh", "nihaî", "nikelâj", "nisaî",
    "nispî", "nizamî", "nohudî", "nuranî", "oligoklâz", "ortoklâz", "otoklâv", "otoplâsti",
    "paralâks", "parlâmentarizm", "parlâmenter", "parlâmento", "parselâsyon", "patlıcanî",
    "pederşahî", "perukâr", "pilâki", "pilâv", "prostelâ", "protoplâzma", "pürmelâl", "pürtelâş",
    "rabbanî", "rahmanî", "rebiyülâhır", "reglân", "regülâtör", "reklâm", "riyazî", "rondelâ",
    "rubaî", "ruhanî", "ruhî", "rustaî", "rölâns", "rölânti", "rölâtif", "rölâtivist",
    "rölâtivite", "rölâtivizm", "salisilât", "salâ", "salâbet", "salâh", "salâhiyet",
    "salâhiyettar", "salât", "salâvat", "samanî", "santurî", "sathî", "sebkihindî",
    "sellemehüsselâm", "selâm", "selâmet", "selâmünaleyküm", "selâset", "selâtin", "semaî",
    "senevî", "seyelân", "siklâmen", "silâh", "silâhendaz", "silâhhane", "silâhlanmak",
    "silâhlık", "silâhsızlanmak", "silâhtar", "silâhçı", "silâhşor", "sincabî", "sirkülâsyon",
    "sitoplâzma", "siyahî", "siyasî", "skolâstik", "spekülâsyon", "spekülâtif", "spekülâtör",
    "stagflâsyon", "stalâgmit", "stalâktit", "sultanî", "sultanîbuselik", "sultanîhüzzam",
    "sultanîyegâh", "suzidilâra", "süflî", "sülâle", "sülûk", "sümbülî", "sütlâç", "sıhhî",
    "sıhrî", "sınaî", "tabelâ", "tadilât", "tafsilât", "tahsilât", "tahvilât", "takdiriilâhî",
    "talâk", "talâkat", "tamburî", "tarçınî", "tasavvufî", "tebeddülât", "tecrübî", "tedafüî",
    "tellâk", "tellâl", "telâ", "telâffuz", "telâfi", "telâki", "telâkki", "telâlama", "telâtin",
    "telâş", "telâşlanmak", "telâşsız", "tenzilât", "terbiyevî", "termoplâst", "teşkilât",
    "teşkilâtlanmak", "teşriî", "tilâvet", "tonilâto", "tufeylî", "tulânî", "tâbiiyet", "tıbbî",
    "udî", "ufkî", "uhrevî", "ukalâ", "ulvî", "usturlâp", "uzvî", "vahşî", "vantilâtör", "vatanî",
    "vaveylâ", "velhâsıl", "velhâsılıkelâm", "velâdet", "velâyet", "velâyetname", "vesselâm",
    "vicdanî", "viglâ", "villâ", "vilâdî", "vilâyet", "volân", "vükelâ", "yabanî", "yayınispî",
    "yevmî", "zamkıarabî", "zarurî", "zatıâlileri", "zatıâliniz", "zebanî", "zebellâ", "zeytunî",
    "zimmî", "ziraî", "zuhurî", "zülâl", "zümrüdî", "zımnî", "ömrübillâh", "örfî", "ülûhiyet",
    "ümmî", "üryanî", "üstüvanî", "İbranîce", "İslâvca", "ırkî", "ıstırarî", "ıtrî", "şakulî",
    "şalakî", "şarabî", "şarkî", "şeddadî", "şehevî", "şehlâ", "şehvanî", "şelâle", "şerî",
    "şeyhülislâm", "şeytanî", "şifahî",
];

pub const ACCEPTED_TRADITIONAL_CIRCUMFLEX_STEMS: &[&str] = &[
    "abadî", "abanî", "abidevî", "acemkürdî", "adalî", "adlî", "ahlakî", "ahlâk", "ahlâki",
    "ahlâkî", "ahlâtıerbaa", "ahlâğ", "ailevî", "aklî", "alelâcayib", "alelâcayip", "alelâde",
    "alelâdelik", "alelâdeliğ", "alenî", "aleykümselâm", "allahüâlem", "allâh", "altunî", "alâ",
    "alâka", "alâkalı", "alâkasız", "amudî", "ananevî", "anî", "anîde", "aramîce", "armudî",
    "arzanî", "arızî", "asabî", "asgarî", "aslî", "asrî", "attilâ", "aynî", "azamî", "azerîce",
    "aşarî", "babıâli", "bahrî", "bakî", "barudî", "bayatîaraban", "bayatîbuselik",
    "bayatîbuseliğ", "bağdadî", "bedevî", "bedihî", "behimî", "bektaşîkavuğu", "beledî", "belâ",
    "belâgad", "belâgat", "berrî", "beyzî", "beyân", "billurî", "billûri", "bismillâh", "buhârî",
    "bâkire", "bîçare", "carî", "celâded", "celâdet", "celâl", "celâllen", "celâllenmek",
    "celâllenmeğ", "celâlî", "cenubî", "cerrahî", "cevabî", "cevvî", "cezaî", "cezâ", "ciddî",
    "cinaî", "cismanî", "coğrafî", "cühelâ", "cüzî", "dahilî", "dairevî", "davudî", "demevî",
    "derunî", "destanî", "duâ", "dâhili", "dâva", "dâvâ", "dünyevî", "ecnebî", "eflatunî",
    "eflâk", "eflâğ", "efsanevî", "ekselâns", "erguvanî", "evlâ", "evlâd", "evlâdiyelik",
    "evlâdiyeliğ", "evlâdüıyal", "evlât", "ezanî", "fahrî", "fanilâ", "farazî", "fağfurî",
    "fedaî", "fellâh", "felsefî", "felâh", "felâked", "felâket", "felâketzede", "fenafillâh",
    "ferahî", "fevkalâde", "fevkanî", "fevrî", "filotillâ", "filâman", "filântrob", "filântrop",
    "filâriz", "filârmoni", "filârmonik", "filârmoniğ", "firarî", "fisebilillâh", "fizikî",
    "flâma", "flâmanca", "flâmangiller", "flâmingo", "flândra", "flânel", "flâvta", "flâş",
    "flâşör", "fulâr", "fuzulî", "fülûs", "fındıkî", "fıtrî", "galvanoplâsti", "galâksi",
    "garamî", "garbî", "garpkârî", "gastrulâ", "gayriahlakî", "gayriahlâki", "gayriahlâkî",
    "gayriciddî", "gayriihtiyarî", "gayriinsanî", "gayriiradî", "gayrikanunî", "gayrinizamî",
    "gayrisafî", "gayrisıhhî", "gayritabiî", "gayrişahsî", "gerillâ", "gilâburu", "glâdyatör",
    "glâse", "glâsyolog", "glâsyoloji", "glâyöl", "guatemalâlı", "gulyabanî", "gulâş", "güllâbi",
    "güllâc", "güllâç", "gümüşî", "hakikî", "halkavî", "halâs", "halâskâr", "halâved", "halâvet",
    "hamasî", "hamî", "harabatî", "harabî", "harbî", "harekî", "harikulâde", "hasbetenlillâh",
    "hasbî", "hasbıhâl", "hattâ", "havarî", "havaî", "haydarî", "hayvanî", "hazarî", "helezonî",
    "helâ", "helâk", "helâl", "helâlleş", "helâlleşmek", "helâlleşmeğ", "helâlzade", "helâğ",
    "hendesî", "hercaî", "hesabî", "heyelân", "heyulâ", "hicrî", "hilâf", "hilâfed", "hilâfet",
    "hilâl", "horasanî", "hulâsa", "hulâsaten", "hususî", "hâdisad", "hâdisat", "hâdise",
    "hâsıla", "hâsılad", "hâsılat", "hâsılı", "hâsılıkelâm", "hükmî", "hüseynî", "hüsnütelâkki",
    "hırpanî", "ibdaî", "iblâğ", "ibranîce", "icrâ", "idadî", "idarî", "iflâh", "iflâs", "ifâde",
    "ihlâl", "ihlâs", "ihtilâc", "ihtilâd", "ihtilâf", "ihtilâl", "ihtilâm", "ihtilâs", "ihtilât",
    "ihtilâç", "ihtiyarî", "ihtiyatî", "ihzarî", "illâ", "illâki", "illâllah", "iltihabî",
    "iltisakî", "iltizamî", "ilâ", "ilâc", "ilâh", "ilâhe", "ilâhi", "ilâhiyad", "ilâhiyat",
    "ilâhî", "ilâm", "ilân", "ilânen", "ilânıaşk", "ilânıaşğ", "ilâve", "ilâveten", "ilâç",
    "imalâd", "imalât", "imalâthane", "imlâ", "indifaî", "indî", "infilâk", "infilâğ", "inhilâl",
    "inkılâb", "inkılâp", "insanî", "insirafî", "insiyakî", "intanî", "inzibatî", "iptidaî",
    "iptilâ", "iradî", "irticaî", "iskalârya", "iskarpelâ", "islamî", "islâm", "islâmî",
    "islâvca", "istidlâl", "istihlâk", "istihlâğ", "istiklâl", "istilâ", "istimlâk", "istimlâğ",
    "istisnaî", "itibarî", "itilâ", "itilâf", "itlâf", "izafî", "izmihlâl", "izolâsyon",
    "izolâtör", "içtimaî", "kalevî", "kalubelâ", "kamuflâj", "kandelâ", "kanunuesasî", "kanunî",
    "kapelâ", "kapitülâsyon", "karakuşî", "karalâhana", "karamelâ", "kastî", "katî", "kavelâ",
    "kekâ", "kelâm", "kelâmıkibar", "kemanî", "kemâl", "kemâlizm", "kiklâ", "kimyevî", "kimyonî",
    "kitabî", "kloroplâsd", "kloroplâst", "klâkson", "klân", "klâpa", "klâs", "klâsik",
    "klâsisizm", "klâsiğ", "klâsman", "klâsör", "klâvsen", "klâvye", "kolâj", "kompilâsyon",
    "kontrgerillâ", "kontrplâk", "kontrplâğ", "korelâsyon", "kromoplâsd", "kromoplâst", "kurşunî",
    "kutsî", "kuzgunî", "kâdir", "kâfî", "kâle", "kânun", "kâtil", "küheylân", "küllî", "külâh",
    "kürdî", "kürevî", "kılâde", "kırmızılâhana", "kısmî", "kıyasî", "lafzî", "lahurî", "lahutî",
    "laubalî", "leylâk", "leylâkî", "leylâğ", "leylî", "limonî", "lisanî", "lâik", "lâiklik",
    "lâikliğ", "lâiğ", "lâkin", "lâyık", "lâyığ", "lâzım", "lökoplâsd", "lökoplâst", "maddî",
    "maderşahî", "mahlâs", "mahrutî", "mahsulâd", "mahsulât", "makferlân", "malî", "malûl",
    "malûllük", "malûllüğ", "malûm", "mamulâd", "mamulât", "manevî", "manipülâsyon",
    "manipülâtör", "manivelâ", "mantıkî", "marazî", "marmelâd", "marmelât", "maî", "meblâğ",
    "mecazî", "mecburî", "meccanî", "medenî", "mehdî", "melâs", "menfî", "menkıbevî", "merlânos",
    "meselâ", "meslekî", "mesnevî", "mevhibeiilâhiye", "mevlevîhane", "mevlâ", "mevlânâ",
    "mevziî", "meçhulâd", "meçhulât", "meşrutî", "midevî", "miladî", "milâd", "milâdi", "milâdî",
    "milât", "mimarî", "mizahî", "modelâj", "modülâsyon", "morulâ", "muallâk", "muallâğ",
    "muamelâd", "muamelât", "mucizevî", "mugalâta", "muhayyerkürdî", "mulâj", "musevî", "musikâr",
    "mutallâka", "muğlâk", "muğlâğ", "mâl", "mâlum", "mâna", "mânâ", "mübalâğa", "mücellâ",
    "müddeiumumî", "mülkî", "münzevî", "müptelâ", "mütalâa", "müştemilâd", "müştemilât",
    "mıknatısî", "nasranî", "nazarî", "nebatî", "nebevî", "nefsanî", "neharî", "neoplâzma",
    "neuzübillâh", "nihaî", "nikelâj", "nisaî", "nispî", "nizamî", "nohudî", "nuranî", "nusayrî",
    "oligoklâz", "ortoklâz", "otoklâv", "otoplâsti", "padişahî", "paralâks", "parlâmentarizm",
    "parlâmenter", "parlâmento", "parselâsyon", "patlıcanî", "pederşahî", "pekâla", "perukâr",
    "pilâki", "pilâv", "plân", "plânla", "plânlama", "prostelâ", "protoplâzma", "pürmelâl",
    "pürtelâş", "rabbanî", "rahmanî", "rebabî", "rebiyülâhır", "reglân", "regülâtör", "reklâm",
    "resûl", "resûlullah", "reyhanî", "riyazî", "rondelâ", "rubaî", "ruhanî", "ruhî", "rustaî",
    "rölâns", "rölânti", "rölâtif", "rölâtivisd", "rölâtivist", "rölâtivite", "rölâtivizm",
    "safî", "salisilâd", "salisilât", "salâ", "salâbed", "salâbet", "salâd", "salâh", "salâhiyed",
    "salâhiyet", "salâhiyettar", "salât", "salâvad", "salâvat", "samanî", "samimî", "santurî",
    "sathî", "sebkihindî", "sellemehüsselâm", "selâm", "selâmed", "selâmet", "selâmünaleyküm",
    "selâsed", "selâset", "selâtin", "semavî", "semaî", "senevî", "seyelân", "siklâmen", "silâh",
    "silâhendaz", "silâhhane", "silâhlan", "silâhlanmak", "silâhlanmağ", "silâhlık", "silâhlığ",
    "silâhsızlan", "silâhsızlanmak", "silâhsızlanmağ", "silâhtar", "silâhçı", "silâhşor",
    "sincabî", "sirkülâsyon", "sitoplâzma", "siyahî", "siyasî", "skolâstik", "skolâstiğ",
    "spekülâsyon", "spekülâtif", "spekülâtör", "stagflâsyon", "stalâgmid", "stalâgmit",
    "stalâktid", "stalâktit", "sultanî", "sultanîbuselik", "sultanîbuseliğ", "sultanîhüzzam",
    "sultanîyegâh", "sunî", "suzidilâra", "süflî", "sülâle", "sülûk", "sülûğ", "sümbülî", "sünnî",
    "süryanîce", "sütlâc", "sütlâç", "sıhhî", "sıhrî", "sınaî", "tabelâ", "tadilâd", "tadilât",
    "tafsilâd", "tafsilât", "tahminî", "tahsilâd", "tahsilât", "tahvilâd", "tahvilât",
    "takdiriilâhî", "talâk", "talâkad", "talâkat", "talâğ", "tamburî", "tarçınî", "tasavvufî",
    "tebeddülâd", "tebeddülât", "tecrübî", "tedafüî", "tellâk", "tellâl", "tellâğ", "telâ",
    "telâffuz", "telâfi", "telâki", "telâkki", "telâlama", "telâtin", "telâş", "telâşlan",
    "telâşlanmak", "telâşlanmağ", "telâşsız", "tenzilâd", "tenzilât", "terbiyevî", "termoplâsd",
    "termoplâst", "teâlâ", "teşkilâd", "teşkilât", "teşkilâtlan", "teşkilâtlanmak",
    "teşkilâtlanmağ", "teşriî", "tilâved", "tilâvet", "tonilâto", "tufeylî", "tulânî", "tâbiiyed",
    "tâbiiyet", "tâkib", "tâkip", "tâleb", "tâlep", "tâyin", "tıbbî", "udî", "ufkî", "uhrevî",
    "ukalâ", "ulvî", "usturlâb", "usturlâp", "usûl", "uzvî", "vahşî", "vantilâtör", "vatanî",
    "vaveylâ", "velhâsıl", "velhâsılıkelâm", "velâded", "velâdet", "velâkin", "velâyed",
    "velâyet", "velâyetname", "vesselâm", "vicdanî", "viglâ", "villâ", "vilâdî", "vilâyed",
    "vilâyet", "volân", "vükelâ", "yabanî", "yayınispî", "yevmî", "yâni", "zamkıarabî", "zarurî",
    "zatıâlileri", "zatıâliniz", "zaviyevî", "zebanî", "zebellâ", "zeytunî", "zimmî", "ziraî",
    "zuhurî", "zâten", "zülâl", "zümrüdî", "zımnî", "âdil", "âli", "ân", "âyed", "âyet", "çividî",
    "îman", "îmân", "ömrübillâh", "örfî", "ülûhiyed", "ülûhiyet", "ümmî", "üryanî", "üstüvanî",
    "ırkî", "ıstırarî", "ıtrî", "şakulî", "şalakî", "şarabî", "şarkî", "şeddadî", "şehevî",
    "şehlâ", "şehvanî", "şelâle", "şenî", "şerî", "şeyhülislâm", "şeytanî", "şifahî",
];

pub const FORBIDDEN_NON_TDK_STEMS: &[&str] = &[
    "acenta", "adele", "afaroz", "afilli", "ahpap", "akibet", "akord", "aktrist", "alanen",
    "aliminyum", "allerji", "alted", "altet", "altetmek", "alıcam", "ambülans", "anfi",
    "antreman", "aparatif", "aperatif", "ardarda", "arefe", "armatur", "artiz", "arzed", "arzet",
    "arzetmek", "asvalt", "ataç", "avkat", "aşcıbaşı", "aşşağı", "bakıcam", "basari", "başbaşa",
    "başed", "başet", "başetmek", "bilader", "bilimum", "biliyom", "birara", "birarada",
    "biraraya", "birsürü", "biryer", "birşekilde", "birşey", "bisküüt", "boşver", "boşvermek",
    "buarada", "büsküvi", "bız", "canbaz", "cel", "civa", "cizik", "cımhuriyet", "dakka", "degiş",
    "degişim", "deil", "dekarasyon", "deodarant", "dersane", "diil", "dinazor", "distiribütör",
    "doğalgaz", "döküman", "eczaane", "egzos", "egzost", "elyazma", "elyazmaları", "elyazması",
    "enazından", "entellektüel", "erezyon", "esortman", "espiri", "eşkiya", "eşortman", "farked",
    "farket", "farketmek", "farketmez", "fasülye", "florasan", "gardolap", "gardrop", "gaste",
    "gayrımenkul", "gayrımüslim", "gayrıresmi", "geciş", "geciştir", "geciştirmek", "gelicem",
    "geliyom", "gidicem", "gidiyom", "haftaiç", "haftaiçi", "haftason", "haftasonu", "haked",
    "haket", "haketmek", "haled", "halisünasyon", "hammadde", "hapşuruk", "harfiyat", "hastahane",
    "hemde", "hergün", "herkez", "herneyse", "hertürlü", "heryer", "herzaman", "herşey",
    "hiçbirşey", "hoşgel", "hoşgeldin", "hoşgeldiniz", "hoşgelmek", "hoşçakal", "hoşçakalmak",
    "hur", "idda", "iddaa", "ilüzyon", "inkilap", "insiyatif", "istakoz", "istibarat", "iyiniyet",
    "içiçe", "kabuled", "kabulet", "kabuletmek", "kacak", "kalörifer", "kanape", "kaparo",
    "karekter", "karnıbahar", "katalok", "katmadeğer", "katolog", "kiprik", "kirbit", "klavuz",
    "klüp", "kolleksiyon", "komser", "konservatuar", "konteynır", "kurdela", "küsürat", "kıravat",
    "laboratuar", "mataryel", "maydonoz", "menapoz", "meraba", "meyva", "mode", "muhattap",
    "müsayit", "mütahit", "müteahit", "onbir", "onbiraylık", "onbiraylığ", "onbirin", "onbirinci",
    "orjinal", "pardesü", "parelel", "parlemento", "pekçok", "peşpeşe", "peşpeşel", "peşpeşele",
    "postahane", "profösör", "proğram", "regülator", "repertuar", "sarfed", "sarfet", "sarfetmek",
    "sarmısak", "sarmısağ", "sağol", "sağolmak", "sağolun", "simulasyon", "stajer", "sözed",
    "sözet", "sözetmek", "süpriz", "sıradışı", "taahüt", "tabiki", "tastik", "tenefüs", "tereya",
    "terked", "terket", "terketmek", "tesbit", "teşebbüz", "transistor", "traş", "vejeteryan",
    "vericem", "yalnış", "yanlız", "yanyana", "yanısıra", "yapıcam", "yapıyom", "yinede",
    "yurtdış", "yurtdışı", "yurtiç", "yurtiçi", "yığıt", "zapted", "zaptet", "zaptetmek",
    "zerafet", "çiğbörek", "çiğböreğ", "çünki", "çünku", "ödünc", "önsöz", "üstüste", "ıklım",
    "ıskonto", "şarz", "şuan", "şuanda", "şöför",
];

pub const ZERO_FREQ_GHOST_EXT_LEMMAS: &[&str] = &[
    "arayön", "birikeç", "diyelek", "dizeç", "düzeçlemek", "farta", "gapar", "gecikim", "ipotez",
    "işlenim", "kayral", "kaşatmak", "sezinç", "sulamaç", "tadiye", "tansif", "toğrul", "tıraka",
    "yapkın", "yaşatım", "çalıştırım", "çelenç", "çileşmek", "çitişmek", "çolum", "ıştın",
];

pub const ZERO_FREQ_GHOST_COMMON_LEMMAS: &[&str] = &[
    "abinler", "adaklanmak", "akemi", "akont", "akpas", "alaza", "alçarak", "alırlık", "amabile",
    "araşit", "argaçlamak", "arkaç", "aysar", "aytışmak", "azışmak", "badya", "basya", "bavlımak",
    "baç", "bağlanak", "becet", "bedik", "bezirlemek", "bultak", "bumlamak", "burağan", "buru",
    "bıkışmak", "caygın", "cemadat", "cerrar", "cumhurca", "daraç", "dayantı", "dayınlar", "delk",
    "derinti", "değeç", "değinti", "dillek", "dincelmek", "dineri", "diniş", "divlek", "dolunmak",
    "doğrusuz", "duraç", "elemge", "ergi", "erkeklenmek", "esirmek", "evç", "eğinti", "eğiç",
    "eğlek", "fak", "faril", "farta", "faska", "foslamak", "furta", "fışlamak", "gadrolmak",
    "gayur", "gelmiç", "gerektirim", "geçek", "geğrek", "gicişmek", "guşa", "gördek",
    "görgülenmek", "göyük", "gözevi", "gözleği", "gıldır", "halanlar", "halfa", "haydalamak",
    "haydatmak", "helikoit", "helikon", "hitan", "hışlamak", "imik", "ineç", "ipilemek", "ivgi",
    "kaballamak", "karkara", "karıntı", "kavrak", "kavraç", "kavzamak", "kaymaklanmak", "kaytak",
    "kaçıntı", "kaşmer", "kebze", "kiniş", "kirtil", "kiyaset", "komot", "koçuşmak", "kullap",
    "kurtçul", "kuşlak", "köseği", "köydeş", "köşeklemek", "küpeği", "kürit", "kıpık", "kısış",
    "kığ", "kığı", "larp", "laski", "lezar", "lorta", "loça", "mahna", "maslup", "mefret",
    "mesame", "mevrut", "ofris", "olçum", "padalya", "paldım", "paraka", "pinel", "piyata",
    "potlanmak", "rakit", "rekiz", "reşme", "sakaf", "saloz", "sangılamak", "sarsık", "saykal",
    "sezimlemek", "sinara", "subra", "subret", "sücut", "süven", "süyek", "sıralaç", "taraba",
    "teltik", "tesvit", "toht", "toplaç", "toplumdaş", "topur", "toput", "uluşmak", "vinter",
    "vırlamak", "yalpı", "yanaz", "yatuk", "yelsemek", "yeğnilemek", "yoğunlaç", "yukaç",
    "yüpürmek", "zanka", "çaker", "çasar", "çecik", "çelgi", "çelmik", "çemrek", "çemçe",
    "çenilemek", "çevirgi", "çiletmek", "çimçek", "çiskin", "önerti", "ürüşmek", "ıhma",
    "ırganmak", "şergil",
];

pub const CORRUPTED_PROPER_SURFACES: &[&str] = &[
    "AIHM", "BEŞIKTAŞ", "BIST", "Benım", "Beşıktaş", "Cebıt", "DIŞIŞLERI", "Dışışleri", "Emıtt",
    "From", "GSYIH", "Hiristiyan", "Hrıstiyan", "Hıristiyan", "Hırıstiyan", "IDEF", "IHA", "IKDP",
    "IKSV", "IMKB", "ISLAM", "ISTANBUL", "ITSO", "IZMIR", "Insıder", "Internatıonal", "Islam",
    "Islamic", "Istanbul", "Izmir", "IĞDIR", "Iğdir", "IŞID", "Işid", "Kadiköy", "Lınkedın",
    "Mcıntyre", "Price", "Reıdın", "Shıeld", "TURKIYE", "TURKİYE", "Turkiye", "TÜRKIYE",
    "TÜrkiye", "Türkİye", "Türkıye", "Tıkrit", "Tıkriti", "Unıversıade", "Yenikapi", "İZMIR",
    "İzmır", "İŞID", "İşid",
];

const ACCEPTED_TRADITIONAL_BARE_CIRCUMFLEX: &[&str] = &[
    "allahüâlem", "fî", "kur'ân", "kur'ân'a", "kur'ân'da", "kur'ân'dan", "kur'ân'ı", "kur'ân'ın",
    "lâ", "resûlü", "yâ", "ûd",
];

const ALLOWED_EXT_ETMEK_VERBS: &[&str] = &[
    "atfetmek", "celbetmek", "defetmek", "dercetmek", "feshetmek", "gasbetmek", "haczetmek",
    "katetmek", "menetmek", "nezretmek", "refetmek", "rehnetmek", "vadetmek",
];

const STRICT_VOWEL_DROP_LEMMAS: &[&str] = &[
    "alın", "ağız", "bağır", "beyin", "boyun", "burun", "göğüs", "karın", "omuz", "oğul",
];

const BARE_ONLY_2CHAR_NOUNS: &[&str] = &[
    "be", "ce", "do", "dü", "fa", "fe", "ge", "he", "je", "ka", "ke", "la", "le", "me", "mi",
    "pe", "ra", "re", "se", "si", "te", "ze", "ğe", "şe",
];

const DOMAIN_SEGMENTS: &[&str] = &[
    "ai", "app", "av", "bel", "biz", "co", "com", "de", "dev", "dr", "edu", "eu", "fr", "gen",
    "gov", "info", "int", "io", "k12", "me", "mil", "name", "net", "org", "pol", "tr", "tv", "uk",
    "us", "web", "xyz",
];

const EXACT_SPLITS: &[(&str, &str)] = &[
    ("ardarda", "art arda"),
    ("ardısıra", "ardı sıra"),
    ("artarda", "art arda"),
    ("başbaşa", "baş başa"),
    ("belkide", "belki de"),
    ("birara", "bir ara"),
    ("birarada", "bir arada"),
    ("biraraya", "bir araya"),
    ("birdaha", "bir daha"),
    ("birkez", "bir kez"),
    ("birsürü", "bir sürü"),
    ("birtek", "bir tek"),
    ("birtürlü", "bir türlü"),
    ("birşekilde", "bir şekilde"),
    ("buarada", "bu arada"),
    ("demekki", "demek ki"),
    ("elbetteki", "elbette ki"),
    ("enazından", "en azından"),
    ("farketmez", "fark etmez"),
    ("haftaiçi", "hafta içi"),
    ("haftasonu", "hafta sonu"),
    ("hemde", "hem de"),
    ("hergün", "her gün"),
    ("herneyse", "her neyse"),
    ("hertürlü", "her türlü"),
    ("herzaman", "her zaman"),
    ("herzamanki", "her zamanki"),
    ("hiçbirşey", "hiçbir şey"),
    ("hoşgeldin", "hoş geldin"),
    ("hoşgeldiniz", "hoş geldiniz"),
    ("hoşçakal", "hoşça kal"),
    ("hoşçakalın", "hoşça kalın"),
    ("iyiki", "iyi ki"),
    ("içiçe", "iç içe"),
    ("onbir", "on bir"),
    ("onbirinci", "on birinci"),
    ("pekçok", "pek çok"),
    ("peşisıra", "peşi sıra"),
    ("peşpeşe", "peş peşe"),
    ("sağol", "sağ ol"),
    ("sağolun", "sağ olun"),
    ("tabiiki", "tabii ki"),
    ("tabiki", "tabii ki"),
    ("yanyana", "yan yana"),
    ("yanısıra", "yanı sıra"),
    ("yinede", "yine de"),
    ("üstüste", "üst üste"),
    ("şuan", "şu an"),
    ("şuanda", "şu anda"),
];


#[inline]
fn bsearch(sorted: &[&str], key: &str) -> bool {
    sorted.binary_search(&key).is_ok()
}

#[inline]
pub fn is_obsolete_tdk_circumflex_lemma(lemma: &str) -> bool {
    bsearch(TDK_OBSOLETE_CIRCUMFLEX_LEMMAS, lemma)
}

#[inline]
pub fn is_forbidden_non_tdk_stem_or_lemma(lemma: &str) -> bool {
    if bsearch(FORBIDDEN_NON_TDK_STEMS, lemma) {
        return true;
    }
    let low = TurkishAlphabet::to_lower_tr(lemma);
    bsearch(FORBIDDEN_NON_TDK_STEMS, &low)
}

#[inline]
pub fn is_domain_segment(lower_seg: &str) -> bool {
    let base = match lower_seg.find(['\'', '’']) {
        Some(idx) => &lower_seg[..idx],
        None => lower_seg,
    };
    bsearch(DOMAIN_SEGMENTS, base)
}

/// Seeds built-in 2023–2026 TDK 12th Edition lemmas, live-TDK official circumflexes, and
/// canonical modern tech/Turkish brand proper nouns into `DynamicStemTrie`, then marks the
/// current watermark as built-in so `clear_user_words` preserves them.
pub fn seed_builtin_modern_lexicon(trie: &mut DynamicStemTrie, bridge: &EntryBridgeView<'_>) {
    // 1. Live-TDK (2026 GTS) official circumflex lemmas missing from Zemberek's static lexicon
    for (lemma, ppos) in [
        ("ismî", PrimaryPos::Adjective),
        ("cismî", PrimaryPos::Adjective),
        ("zatî", PrimaryPos::Adjective),
        ("ilahî", PrimaryPos::Adjective),
        ("tâbii", PrimaryPos::Adjective),
        ("hâki", PrimaryPos::Adjective),
        ("telkâri", PrimaryPos::Adjective),
        ("halükârda", PrimaryPos::Adverb),
        ("halaskâr", PrimaryPos::Adjective),
        ("hâletiruhiye", PrimaryPos::Noun),
    ] {
        let _ = trie.add_item(lemma, ppos, SecondaryPos::None, RootAttrMask::EMPTY, bridge);
    }

    // 2. July 2023 TDK 12th Edition updates & high-value modern Turkish nouns/adjectives
    let voicing = RootAttrMask::EMPTY.with(RootAttribute::Voicing);
    let no_voicing = RootAttrMask::EMPTY.with(RootAttribute::NoVoicing);
    for (lemma, ppos, attrs) in [
        ("çibörek", PrimaryPos::Noun, voicing),
        ("yakantop", PrimaryPos::Noun, no_voicing),
        ("akçaarmut", PrimaryPos::Noun, voicing),
        ("yörük", PrimaryPos::Noun, voicing),
        ("sultanefendi", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("ünvan", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("farkındalık", PrimaryPos::Noun, voicing),
        ("sürdürülebilirlik", PrimaryPos::Noun, voicing),
        ("yazılımcılık", PrimaryPos::Noun, voicing),
        ("ekosistem", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("dijitalleşme", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("çevrimiçi", PrimaryPos::Adjective, RootAttrMask::EMPTY),
        ("çevrimdışı", PrimaryPos::Adjective, RootAttrMask::EMPTY),
        ("kapsayıcılık", PrimaryPos::Noun, voicing),
        ("karbonsuzlaşma", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("biyoçeşitlilik", PrimaryPos::Noun, voicing),
        ("dezenformasyon", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("inovasyon", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("otomasyon", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("optimizasyon", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("regülasyon", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("simülasyon", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("ölçeklenebilirlik", PrimaryPos::Noun, voicing),
        ("erişilebilirlik", PrimaryPos::Noun, voicing),
        ("kullanılabilirlik", PrimaryPos::Noun, voicing),
        ("mikroişlemci", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("yarıiletken", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("blokzincir", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("fintek", PrimaryPos::Noun, no_voicing),
        ("pandemi", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("varyant", PrimaryPos::Noun, no_voicing),
        ("bilişsel", PrimaryPos::Adjective, RootAttrMask::EMPTY),
        ("yönetişim", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("özyönetim", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("empatik", PrimaryPos::Adjective, no_voicing),
        ("proaktif", PrimaryPos::Adjective, RootAttrMask::EMPTY),
        ("interaktif", PrimaryPos::Adjective, RootAttrMask::EMPTY),
        ("algoritmik", PrimaryPos::Adjective, no_voicing),
        ("paydaş", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("kapsayıcı", PrimaryPos::Adjective, RootAttrMask::EMPTY),
        ("arabulucu", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("arabuluculuk", PrimaryPos::Noun, voicing),
        ("uzlaştırmacı", PrimaryPos::Noun, RootAttrMask::EMPTY),
        ("uzlaştırmacılık", PrimaryPos::Noun, voicing),
        ("uyuşmazlık", PrimaryPos::Noun, voicing),
        ("yüklenici", PrimaryPos::Noun, RootAttrMask::EMPTY),
    ] {
        let _ = trie.add_item(lemma, ppos, SecondaryPos::None, attrs, bridge);
    }

    // 3. Modern tech, AI, banking, and Turkish industrial proper nouns & acronyms
    for (lemma, pron, spos) in [
        ("DeepSeek", Some("dipsik"), SecondaryPos::ProperNoun),
        ("AJet", Some("ajet"), SecondaryPos::ProperNoun),
        ("OpenAI", Some("opıneyay"), SecondaryPos::ProperNoun),
        ("ChatGPT", Some("çetcipti"), SecondaryPos::ProperNoun),
        ("Anthropic", Some("antropik"), SecondaryPos::ProperNoun),
        ("Claude", Some("klod"), SecondaryPos::ProperNoun),
        ("Enpara", Some("enpara"), SecondaryPos::ProperNoun),
        ("Papara", Some("papara"), SecondaryPos::ProperNoun),
        ("Trendyol", Some("trendyol"), SecondaryPos::ProperNoun),
        ("Hepsiburada", Some("hepsiburada"), SecondaryPos::ProperNoun),
        ("Getir", Some("getir"), SecondaryPos::ProperNoun),
        ("Baykar", Some("baykar"), SecondaryPos::ProperNoun),
        ("Havelsan", Some("havelsan"), SecondaryPos::ProperNoun),
        ("Roketsan", Some("roketsan"), SecondaryPos::ProperNoun),
        ("WhatsApp", Some("vatsap"), SecondaryPos::ProperNoun),
        ("YouTube", Some("yutup"), SecondaryPos::ProperNoun),
        ("Instagram", Some("instagram"), SecondaryPos::ProperNoun),
        ("TikTok", Some("tiktok"), SecondaryPos::ProperNoun),
        ("LinkedIn", Some("linkdin"), SecondaryPos::ProperNoun),
        ("Spotify", Some("spotifay"), SecondaryPos::ProperNoun),
        ("Netflix", Some("netfliks"), SecondaryPos::ProperNoun),
        ("TOGG", Some("tog"), SecondaryPos::Abbreviation),
        ("TEKNOFEST", Some("teknofest"), SecondaryPos::Abbreviation),
        ("HAVELSAN", Some("havelsan"), SecondaryPos::Abbreviation),
        ("ROKETSAN", Some("roketsan"), SecondaryPos::Abbreviation),
        ("ASELSAN", Some("aselsan"), SecondaryPos::Abbreviation),
        ("BAYKAR", Some("baykar"), SecondaryPos::Abbreviation),
        ("TUSAŞ", Some("tusaş"), SecondaryPos::Abbreviation),
        ("KVKK", None, SecondaryPos::Abbreviation),
        ("BDDK", None, SecondaryPos::Abbreviation),
        ("EPDK", None, SecondaryPos::Abbreviation),
        ("BTK", None, SecondaryPos::Abbreviation),
        ("AFAD", Some("afad"), SecondaryPos::Abbreviation),
    ] {
        let _ = trie.add_item_with_pronunciation(
            lemma,
            pron,
            PrimaryPos::Noun,
            spos,
            RootAttrMask::EMPTY,
            bridge,
        );
    }

    trie.mark_current_as_builtin();
}

#[inline]
pub fn is_corrupted_proper_or_allcaps_surface(surface: &str) -> bool {
    let base = match surface.find(['\'', '’']) {
        Some(idx) => &surface[..idx],
        None => surface,
    };
    if bsearch(CORRUPTED_PROPER_SURFACES, base) {
        return true;
    }
    base.starts_with("Hıristiyan")
        || base.starts_with("Hrıstiyan")
        || base.starts_with("Hırıstiyan")
        || base.starts_with("Hiristiyan")
}

pub fn is_forbidden_non_tdk_analysis(
    analysis: &SingleAnalysis,
    graph: &LexiconGraph<'_>,
    surface: &str,
    surface_low: &str,
) -> bool {
    if is_corrupted_proper_or_allcaps_surface(surface) {
        return true;
    }
    if surface == "birgün"
        || surface.starts_with("hristiyan")
        || surface_low.starts_with("hıristiyan")
        || surface_low.starts_with("hrıstiyan")
        || surface_low.starts_with("hırıstiyan")
        || surface_low.starts_with("hiristiyan")
    {
        return true;
    }
    let stem = analysis.stem();
    if bsearch(FORBIDDEN_NON_TDK_STEMS, stem) || bsearch(FORBIDDEN_NON_TDK_STEMS, surface_low) {
        return true;
    }
    let lemma = analysis.item.lemma(graph);
    let lemma_low = TurkishAlphabet::to_lower_tr(&lemma);
    if bsearch(FORBIDDEN_NON_TDK_STEMS, &lemma_low)
        || bsearch(ZERO_FREQ_GHOST_EXT_LEMMAS, lemma.as_ref())
    {
        return true;
    }
    // Non-TDK `standard` / `metod` bare forms (while keeping bound `standardı` / `metodu`)
    if matches!(surface_low, "standard" | "metod") {
        return true;
    }
    // Non-TDK joined `-etmek` verbs carrying `Ext` (except glottal legal verbs & bare `haletmek`)
    let rattrs = analysis.item.root_attrs(graph);
    if rattrs.contains(RootAttribute::Ext) && lemma_low.ends_with("etmek") {
        if lemma_low == "haletmek" {
            if surface_low != "haletmek" {
                return true;
            }
        } else if !bsearch(ALLOWED_EXT_ETMEK_VERBS, &lemma_low) {
            return true;
        }
    }
    // Strict vowel-dropping body-part/kinship nouns (`burun -> burnu`, reject `*burunu`)
    if bsearch(STRICT_VOWEL_DROP_LEMMAS, lemma.as_ref())
        && !rattrs.contains(RootAttribute::LastVowelDrop)
    {
        let ending = analysis.ending();
        if ending.chars().next().is_some_and(TurkishAlphabet::is_vowel) {
            return true;
        }
    }
    // 2-letter musical notes / letter names stay bare-only (`*dülerle` rejected)
    stem.chars().count() == 2
        && analysis.item.primary_pos(graph) == PrimaryPos::Noun
        && bsearch(BARE_ONLY_2CHAR_NOUNS, stem)
        && !analysis.ending().is_empty()
}

pub fn is_unattested_ghost_analysis(
    analysis: &SingleAnalysis,
    graph: &LexiconGraph<'_>,
    surface_low: &str,
    unigram_count: u32,
) -> bool {
    let lemma = analysis.item.lemma(graph);
    if bsearch(ZERO_FREQ_GHOST_EXT_LEMMAS, lemma.as_ref()) {
        return true;
    }
    if !bsearch(ZERO_FREQ_GHOST_COMMON_LEMMAS, lemma.as_ref()) {
        return false;
    }
    if surface_low == lemma.as_ref() || unigram_count >= 2 {
        return false;
    }
    if lemma.as_ref() == "baç"
        && matches!(
            surface_low,
            "bacı" | "baca" | "baçta" | "baçtan" | "bacın" | "baçlar"
        )
    {
        return false;
    }
    true
}

pub fn is_candidate_disallowed_in_modern_spell(
    analysis: &SingleAnalysis,
    graph: &LexiconGraph<'_>,
    formatted: &str,
    input_low: &str,
) -> bool {
    if is_corrupted_proper_or_allcaps_surface(formatted) {
        return true;
    }
    let fmt_low = TurkishAlphabet::to_lower_tr(formatted);
    if is_forbidden_non_tdk_analysis(analysis, graph, formatted, &fmt_low) {
        return true;
    }
    let lemma = analysis.item.lemma(graph);
    bsearch(ZERO_FREQ_GHOST_COMMON_LEMMAS, lemma.as_ref()) && input_low != lemma.as_ref()
}

/// Validates traditional pre-2005 nispet `-î` and classical/legal circumflex words (`ciddî`,
/// `adlîdir`, `usûl`, `malûllük`, `lâkin`, `selâm`, `ahlâkî`, `tâkibi`, `Kur'ân'da`) while
/// rejecting suffix circumflexes (`*gelîyor`), native/Western traps (`*kitâp`), and twin-`â`
/// typos (`hâla`, `halâ`).
pub fn is_accepted_traditional_circumflex_word(
    surface: &str,
    morph_strict: &TurkishMorphology<'_>,
    dynamic: Option<&DynamicStemTrie>,
    scratch: &mut AnalyzerScratch,
) -> bool {
    if !TurkishAlphabet::contains_circumflex(surface) {
        return false;
    }
    let surf_low = TurkishAlphabet::normalize_apostrophe(&TurkishAlphabet::to_lower_tr(surface));
    if surf_low.starts_with("hâla") || surf_low.starts_with("halâ") {
        return false;
    }
    if bsearch(ACCEPTED_TRADITIONAL_BARE_CIRCUMFLEX, &surf_low) {
        return true;
    }

    let plain = TurkishAlphabet::normalize_circumflex(surface);
    if plain == surface {
        return false;
    }
    let case_type = WordAnalysisSurfaceFormatter::guess_case(&plain);
    let apos = if plain.contains('’') {
        Some("’")
    } else if plain.contains('\'') {
        Some("'")
    } else {
        None
    };
    let analyses = morph_strict.analyze_word_analyses(&plain, dynamic, scratch);
    for a in &analyses {
        if a.is_unknown() || a.is_runtime(&morph_strict.graph) {
            continue;
        }
        let fmt_ok = if case_type == CaseType::MixedCase {
            let spos = a.item.secondary_pos(&morph_strict.graph);
            (spos == SecondaryPos::ProperNoun || spos == SecondaryPos::Abbreviation)
                && TurkishAlphabet::normalize_circumflex(
                    &WordAnalysisSurfaceFormatter::format(a, &morph_strict.graph, apos),
                ) == plain
        } else {
            WordAnalysisSurfaceFormatter::can_be_formatted(a, &morph_strict.graph, case_type)
                && {
                    let f = WordAnalysisSurfaceFormatter::format_to_case(
                        a,
                        &morph_strict.graph,
                        case_type,
                        apos,
                    );
                    f == plain || TurkishAlphabet::normalize_circumflex(&f) == plain
                }
        };
        if !fmt_ok {
            continue;
        }
        let plain_low = TurkishAlphabet::to_lower_tr(&plain);
        if is_forbidden_non_tdk_analysis(a, &morph_strict.graph, &plain, &plain_low) {
            continue;
        }

        if let Some(apos_b) = surface.find(['\'', '’']) {
            let stem_chars = surface[..apos_b].chars().count();
            if surface.chars().skip(stem_chars).any(TurkishAlphabet::is_circumflex) {
                continue;
            }
            let circ_stem: String = TurkishAlphabet::to_lower_tr(&surface[..apos_b])
                .chars()
                .filter(|&c| c != '-' && c != '.')
                .collect();
            if bsearch(ACCEPTED_TRADITIONAL_CIRCUMFLEX_STEMS, &circ_stem) {
                return true;
            }
            continue;
        }

        for st in a.get_stems() {
            let st_chars = st.chars().count();
            if surface.chars().skip(st_chars).any(TurkishAlphabet::is_circumflex) {
                continue;
            }
            let circ_stem: String = surf_low
                .chars()
                .take(st_chars)
                .filter(|&c| c != '\'' && c != '-' && c != '.')
                .collect();
            if bsearch(ACCEPTED_TRADITIONAL_CIRCUMFLEX_STEMS, &circ_stem) {
                return true;
            }
        }
    }
    false
}

fn apply_input_casing(template: &str, replacement_low_or_cased: &str) -> String {
    let case_type = WordAnalysisSurfaceFormatter::guess_case(template);
    match case_type {
        CaseType::UpperCase => TurkishAlphabet::to_upper_tr(replacement_low_or_cased),
        CaseType::TitleCase => {
            if replacement_low_or_cased
                .chars()
                .next()
                .is_some_and(char::is_uppercase)
            {
                String::from(replacement_low_or_cased)
            } else {
                TurkishAlphabet::capitalize_tr(replacement_low_or_cased)
            }
        }
        _ => String::from(replacement_low_or_cased),
    }
}

fn shift_suffix_harmony_back_to_front(suf: &str) -> String {
    suf.chars()
        .map(|c| match c {
            'a' => 'e',
            'ı' => 'i',
            'o' => 'ö',
            'u' => 'ü',
            _ => c,
        })
        .collect()
}

fn shift_suffix_harmony_front_to_back(suf: &str) -> String {
    suf.chars()
        .map(|c| match c {
            'e' => 'a',
            'i' => 'ı',
            'ö' => 'o',
            'ü' => 'u',
            _ => c,
        })
        .collect()
}

fn is_strict_lower_morph_valid(
    word_low: &str,
    morph_strict: &TurkishMorphology<'_>,
    dynamic: Option<&DynamicStemTrie>,
    scratch: &mut AnalyzerScratch,
) -> bool {
    let analyses = morph_strict.analyze_word_analyses(word_low, dynamic, scratch);
    analyses.iter().any(|a| {
        !a.is_unknown()
            && !a.is_runtime(&morph_strict.graph)
            && WordAnalysisSurfaceFormatter::can_be_formatted(
                a,
                &morph_strict.graph,
                CaseType::LowerCase,
            )
            && WordAnalysisSurfaceFormatter::format_to_case(
                a,
                &morph_strict.graph,
                CaseType::LowerCase,
                None,
            ) == word_low
            && !is_forbidden_non_tdk_analysis(a, &morph_strict.graph, word_low, word_low)
    })
}

/// Deterministic fast path for non-TDK `Ext` stems, 3-vowel harmony shifts (`meyvasına -> meyvesine`,
/// `acentasında -> acentesinde`), proper-noun `I/İ/ı/i` repairs (`ISTANBUL -> İSTANBUL`, `TÜRKIYE -> TÜRKİYE`,
/// `hıristiyan -> Hristiyan`), open-compound splits (`elyazması -> el yazması`, `önsöz -> ön söz`,
/// `yurtdışında -> yurt dışında`), and joined question-clitic splits (`biliyormusun -> biliyor musun`).
pub fn rewrite_non_tdk_or_runon(
    surface: &str,
    morph_strict: &TurkishMorphology<'_>,
    dynamic: Option<&DynamicStemTrie>,
    scratch: &mut AnalyzerScratch,
) -> Option<(OrthographyRewriteKind, String)> {
    if surface.is_empty() || surface.len() > 96 {
        return None;
    }

    // 1. Corrupted ProperNoun / ALL-CAPS dotless-I exact & apostrophe-stem repairs
    let (base_part, apos_tail) = match surface.find(['\'', '’']) {
        Some(idx) => (&surface[..idx], &surface[idx..]),
        None => (surface, ""),
    };
    let fixed_proper_base: Option<&str> = match base_part {
        "ISTANBUL" => Some("İSTANBUL"),
        "Istanbul" => Some("İstanbul"),
        "TÜRKIYE" | "TURKIYE" | "TURKİYE" => Some("TÜRKİYE"),
        "Türkıye" | "Turkiye" | "TÜrkiye" | "Türkİye" => Some("Türkiye"),
        "IZMIR" | "İZMIR" => Some("İZMİR"),
        "Izmir" | "İzmır" => Some("İzmir"),
        "ISLAM" => Some("İSLAM"),
        "Islam" => Some("İslam"),
        "IĞDIR" => Some("IĞDIR"),
        "Iğdir" => Some("Iğdır"),
        "BEŞIKTAŞ" => Some("BEŞİKTAŞ"),
        "Beşıktaş" => Some("Beşiktaş"),
        "DIŞIŞLERI" => Some("DIŞİŞLERİ"),
        "Dışışleri" => Some("Dışişleri"),
        "Kadiköy" => Some("Kadıköy"),
        "Yenikapi" => Some("Yenikapı"),
        "IŞID" | "İŞID" => Some("IŞİD"),
        "İşid" | "Işid" => Some("IŞİD"),
        "AIHM" => Some("AİHM"),
        "BIST" => Some("BİST"),
        "GSYIH" => Some("GSYİH"),
        "IMKB" => Some("İMKB"),
        "IKSV" => Some("İKSV"),
        "ITSO" => Some("İTSO"),
        "IDEF" => Some("İDEF"),
        "IKDP" => Some("İKDP"),
        "IHA" => Some("İHA"),
        "Lınkedın" => Some("LinkedIn"),
        _ => None,
    };
    if let Some(fb) = fixed_proper_base {
        let mut out = String::with_capacity(fb.len() + apos_tail.len());
        out.push_str(fb);
        out.push_str(apos_tail);
        if out != surface {
            return Some((OrthographyRewriteKind::LexicalSpelling, out));
        }
    }

    let low = TurkishAlphabet::to_lower_tr(surface);

    // `hristiyan*` / `hıristiyan*` / `Hıristiyan*` -> `Hristiyan*` (TDK capitalizes ethnonym/religion derivatives too)
    for bad_chr_pref in [
        "hıristiyan",
        "hrıstiyan",
        "hırıstiyan",
        "hiristiyan",
        "hristiyan",
    ] {
        if let Some(tail) = low.strip_prefix(bad_chr_pref) {
            if bad_chr_pref == "hristiyan" && surface.starts_with("Hristiyan") {
                break;
            }
            let mut cand = String::with_capacity("Hristiyan".len() + tail.len());
            cand.push_str(if WordAnalysisSurfaceFormatter::guess_case(surface) == CaseType::UpperCase {
                "HRİSTİYAN"
            } else {
                "Hristiyan"
            });
            if WordAnalysisSurfaceFormatter::guess_case(surface) == CaseType::UpperCase {
                cand.push_str(&TurkishAlphabet::to_upper_tr(tail));
            } else {
                cand.push_str(tail);
            }
            if cand != surface {
                return Some((OrthographyRewriteKind::LexicalSpelling, cand));
            }
        }
    }

    // Twin-`â` typos `hâla` / `halâ` -> `hâlâ`
    if low == "hâla" || low == "halâ" {
        return Some((
            OrthographyRewriteKind::LexicalSpelling,
            apply_input_casing(surface, "hâlâ"),
        ));
    }

    // Lowercase-only `"birgün"` -> `"bir gün"` (capitalized `"Birgün"` mid-sentence can be a proper name; sentence-initial `"Birgün"` handled if lowercase)
    if surface == "birgün" {
        return Some((OrthographyRewriteKind::SplitMerge, String::from("bir gün")));
    }

    // 2. Exact fixed multi-word splits
    if let Ok(idx) = EXACT_SPLITS.binary_search_by_key(&low.as_str(), |&(k, _)| k) {
        return Some((
            OrthographyRewriteKind::SplitMerge,
            apply_input_casing(surface, EXACT_SPLITS[idx].1),
        ));
    }

    // 3. Inflectable open-compound prefix splits (`elyazması -> el yazması`, `önsözünde -> ön sözünde`, `yurtdışında -> yurt dışında`, `boşverin -> boş verin`, `farketti -> fark etti`)
    const PREFIX_SPLITS: &[(&str, &str, &str)] = &[
        ("elyazma", "el", "yazma"),
        ("önsöz", "ön", "söz"),
        ("yurtdış", "yurt", "dış"),
        ("yurtiç", "yurt", "iç"),
        ("sıradış", "sıra", "dış"),
        ("iyiniyet", "iyi", "niyet"),
        ("kötüniyet", "kötü", "niyet"),
        ("haftason", "hafta", "son"),
        ("haftaiç", "hafta", "iç"),
        ("doğalgaz", "doğal", "gaz"),
        ("hammadde", "ham", "madde"),
        ("katmadeğer", "katma", "değer"),
        ("boşver", "boş", "ver"),
        ("hoşgel", "hoş", "gel"),
        ("herşey", "her", "şey"),
        ("birşey", "bir", "şey"),
        ("hiçbirşey", "hiçbir", "şey"),
        ("heryer", "her", "yer"),
        ("biryer", "bir", "yer"),
        ("onbir", "on", "bir"),
        ("farket", "fark", "et"),
        ("farked", "fark", "ed"),
        ("terket", "terk", "et"),
        ("terked", "terk", "ed"),
        ("arzet", "arz", "et"),
        ("arzed", "arz", "ed"),
        ("sarfet", "sarf", "et"),
        ("sarfed", "sarf", "ed"),
        ("haket", "hak", "et"),
        ("haked", "hak", "ed"),
    ];
    for &(bad_pref, w1, w2_stem) in PREFIX_SPLITS {
        if let Some(tail) = low.strip_prefix(bad_pref) {
            let mut second = String::with_capacity(w2_stem.len() + tail.len());
            second.push_str(w2_stem);
            second.push_str(tail);
            if is_strict_lower_morph_valid(&second, morph_strict, dynamic, scratch) {
                let mut joined = String::with_capacity(w1.len() + 1 + second.len());
                joined.push_str(w1);
                joined.push(' ');
                joined.push_str(&second);
                return Some((
                    OrthographyRewriteKind::SplitMerge,
                    apply_input_casing(surface, &joined),
                ));
            }
        }
    }

    // 4. Back <-> Front 3-vowel harmony stem shifts (`meyvasına -> meyvesine`, `acentasında -> acentesinde`, `kurdelasına -> kurdelesine`, `adelesine -> adalesine`)
    for (wrong_back, right_front) in [
        ("meyva", "meyve"),
        ("acenta", "acente"),
        ("kurdela", "kurdele"),
    ] {
        if let Some(tail) = low.strip_prefix(wrong_back) {
            let shifted_tail = shift_suffix_harmony_back_to_front(tail);
            let mut cand = String::with_capacity(right_front.len() + shifted_tail.len());
            cand.push_str(right_front);
            cand.push_str(&shifted_tail);
            if is_strict_lower_morph_valid(&cand, morph_strict, dynamic, scratch) {
                return Some((
                    OrthographyRewriteKind::LexicalSpelling,
                    apply_input_casing(surface, &cand),
                ));
            }
        }
    }
    if let Some(tail) = low.strip_prefix("adele") {
        let shifted_tail = shift_suffix_harmony_front_to_back(tail);
        let mut cand = String::with_capacity("adale".len() + shifted_tail.len());
        cand.push_str("adale");
        cand.push_str(&shifted_tail);
        if is_strict_lower_morph_valid(&cand, morph_strict, dynamic, scratch) {
            return Some((
                OrthographyRewriteKind::LexicalSpelling,
                apply_input_casing(surface, &cand),
            ));
        }
    }

    // 5. Inflectable non-TDK lexical stem replacements (`karnıbahar -> karnabahar`, `kaparo -> kapora`, `çiğbörek -> çibörek`, `sarmısak -> sarımsak`, etc.)
    const LEXICAL_STEM_REWRITES: &[(&str, &str)] = &[
        ("afaroz", "aforoz"),
        ("ahpap", "ahbap"),
        ("akibet", "akıbet"),
        ("aktrist", "aktris"),
        ("alanen", "alenen"),
        ("aliminyum", "alüminyum"),
        ("allerji", "alerji"),
        ("ambülans", "ambulans"),
        ("anfi", "amfi"),
        ("antreman", "antrenman"),
        ("aparatif", "aperitif"),
        ("aperatif", "aperitif"),
        ("arefe", "arife"),
        ("asvalt", "asfalt"),
        ("aşşağı", "aşağı"),
        ("bilader", "birader"),
        ("bilimum", "bilumum"),
        ("büsküvi", "bisküvi"),
        ("canbaz", "cambaz"),
        ("civa", "cıva"),
        ("dekarasyon", "dekorasyon"),
        ("deodarant", "deodorant"),
        ("dersane", "dershane"),
        ("dinazor", "dinozor"),
        ("distiribütör", "distribütör"),
        ("döküman", "doküman"),
        ("eczaane", "eczane"),
        ("egzos", "egzoz"),
        ("egzost", "egzoz"),
        ("entellektüel", "entelektüel"),
        ("erezyon", "erozyon"),
        ("esortman", "eşofman"),
        ("espiri", "espri"),
        ("eşortman", "eşofman"),
        ("fasülye", "fasulye"),
        ("florasan", "floresan"),
        ("gardolap", "gardırop"),
        ("gardrop", "gardırop"),
        ("gaste", "gazete"),
        ("halisünasyon", "halüsinasyon"),
        ("hapşuruk", "hapşırık"),
        ("harfiyat", "hafriyat"),
        ("hastahane", "hastane"),
        ("herkez", "herkes"),
        ("idda", "iddia"),
        ("iddaa", "iddia"),
        ("ilüzyon", "illüzyon"),
        ("inkilap", "inkılap"),
        ("insiyatif", "inisiyatif"),
        ("istibarat", "istihbarat"),
        ("itibariyle", "itibarıyla"),
        ("kalörifer", "kalorifer"),
        ("kanape", "kanepe"),
        ("kaparo", "kapora"),
        ("karekter", "karakter"),
        ("karnıbahar", "karnabahar"),
        ("katalok", "katalog"),
        ("katolog", "katalog"),
        ("kiprik", "kirpik"),
        ("kirbit", "kibrit"),
        ("klavuz", "kılavuz"),
        ("klüp", "kulüp"),
        ("kolleksiyon", "koleksiyon"),
        ("komser", "komiser"),
        ("konservatuar", "konservatuvar"),
        ("kıravat", "kravat"),
        ("laboratuar", "laboratuvar"),
        ("mataryel", "materyal"),
        ("maydonoz", "maydanoz"),
        ("menapoz", "menopoz"),
        ("meraba", "merhaba"),
        ("muhattap", "muhatap"),
        ("müsayit", "müsait"),
        ("mütahit", "müteahhit"),
        ("müteahit", "müteahhit"),
        ("orjinal", "orijinal"),
        ("pardesü", "pardösü"),
        ("parelel", "paralel"),
        ("parlemento", "parlamento"),
        ("postahane", "postane"),
        ("profösör", "profesör"),
        ("proğram", "program"),
        ("repertuar", "repertuvar"),
        ("sarmısak", "sarımsak"),
        ("sarmısağ", "sarımsağ"),
        ("seyehat", "seyahat"),
        ("stajer", "stajyer"),
        ("süpriz", "sürpriz"),
        ("taahüt", "taahhüt"),
        ("tastik", "tasdik"),
        ("tenefüs", "teneffüs"),
        ("tesbit", "tespit"),
        ("teşebbüz", "teşebbüs"),
        ("traş", "tıraş"),
        ("vejeteryan", "vejetaryen"),
        ("yalnış", "yanlış"),
        ("yanlız", "yalnız"),
        ("zerafet", "zarafet"),
        ("çiğbörek", "çibörek"),
        ("çiğböreğ", "çiböreğ"),
        ("çünki", "çünkü"),
        ("şarz", "şarj"),
        ("şöför", "şoför"),
    ];
    for &(bad_stem, good_stem) in LEXICAL_STEM_REWRITES {
        if let Some(tail) = low.strip_prefix(bad_stem) {
            let mut cand = String::with_capacity(good_stem.len() + tail.len());
            cand.push_str(good_stem);
            cand.push_str(tail);
            if cand == good_stem
                || is_strict_lower_morph_valid(&cand, morph_strict, dynamic, scratch)
            {
                return Some((
                    OrthographyRewriteKind::LexicalSpelling,
                    apply_input_casing(surface, &cand),
                ));
            }
        }
    }
    if matches!(low.as_str(), "standard" | "metod") {
        let good = if low == "standard" { "standart" } else { "metot" };
        return Some((
            OrthographyRewriteKind::LexicalSpelling,
            apply_input_casing(surface, good),
        ));
    }

    // 6. Joined multi-char Turkish question clitics (`biliyormusun -> biliyor musun`, `gelecekmisiniz -> gelecek misiniz`)
    const MULTI_CHAR_Q_CLITICS: &[&str] = &[
        "mısınız", "misiniz", "musunuz", "müsünüz", "mısın", "misin", "musun", "müsün",
        "mıyım", "miyim", "muyum", "müyüm", "mıyız", "miyiz", "muyuz", "müyüz",
        "mıydı", "miydi", "muydu", "müydü", "mıdır", "midir", "mudur", "müdür",
    ];
    for &qc in MULTI_CHAR_Q_CLITICS {
        if let Some(head) = low.strip_suffix(qc) {
            if head.chars().count() >= 2
                && is_strict_lower_morph_valid(head, morph_strict, dynamic, scratch)
            {
                let mut split = String::with_capacity(head.len() + 1 + qc.len());
                split.push_str(head);
                split.push(' ');
                split.push_str(qc);
                return Some((
                    OrthographyRewriteKind::SplitMerge,
                    apply_input_casing(surface, &split),
                ));
            }
        }
    }
    // 2-char question clitic `-mı/-mi/-mu/-mü` after unambiguous verbal/existential endings
    for qc2 in ["mı", "mi", "mu", "mü"] {
        if let Some(head) = low.strip_suffix(qc2) {
            let unambiguous_head = matches!(head, "var" | "yok" | "değil" | "olur" | "olmaz" | "mümkün" | "gerekir")
                || head.ends_with("iyor")
                || head.ends_with("ıyor")
                || head.ends_with("uyor")
                || head.ends_with("üyor")
                || head.ends_with("acak")
                || head.ends_with("ecek")
                || head.ends_with("abilir")
                || head.ends_with("ebilir");
            if unambiguous_head
                && is_strict_lower_morph_valid(head, morph_strict, dynamic, scratch)
            {
                let mut split = String::with_capacity(head.len() + 1 + qc2.len());
                split.push_str(head);
                split.push(' ');
                split.push_str(qc2);
                return Some((
                    OrthographyRewriteKind::SplitMerge,
                    apply_input_casing(surface, &split),
                ));
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_sorted(slice: &[&str], name: &str) {
        for w in slice.windows(2) {
            assert!(w[0] < w[1], "{name} not strictly sorted at {:?} >= {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn all_binary_search_slices_are_strictly_sorted() {
        assert_sorted(TDK_OBSOLETE_CIRCUMFLEX_LEMMAS, "TDK_OBSOLETE_CIRCUMFLEX_LEMMAS");
        assert_sorted(ACCEPTED_TRADITIONAL_CIRCUMFLEX_STEMS, "ACCEPTED_TRADITIONAL_CIRCUMFLEX_STEMS");
        assert_sorted(FORBIDDEN_NON_TDK_STEMS, "FORBIDDEN_NON_TDK_STEMS");
        assert_sorted(ZERO_FREQ_GHOST_EXT_LEMMAS, "ZERO_FREQ_GHOST_EXT_LEMMAS");
        assert_sorted(ZERO_FREQ_GHOST_COMMON_LEMMAS, "ZERO_FREQ_GHOST_COMMON_LEMMAS");
        assert_sorted(CORRUPTED_PROPER_SURFACES, "CORRUPTED_PROPER_SURFACES");
        assert_sorted(ACCEPTED_TRADITIONAL_BARE_CIRCUMFLEX, "ACCEPTED_TRADITIONAL_BARE_CIRCUMFLEX");
        assert_sorted(ALLOWED_EXT_ETMEK_VERBS, "ALLOWED_EXT_ETMEK_VERBS");
        assert_sorted(STRICT_VOWEL_DROP_LEMMAS, "STRICT_VOWEL_DROP_LEMMAS");
        assert_sorted(BARE_ONLY_2CHAR_NOUNS, "BARE_ONLY_2CHAR_NOUNS");
        assert_sorted(DOMAIN_SEGMENTS, "DOMAIN_SEGMENTS");
        for w in EXACT_SPLITS.windows(2) {
            assert!(w[0].0 < w[1].0, "EXACT_SPLITS not sorted at {:?} >= {:?}", w[0].0, w[1].0);
        }
    }
}
