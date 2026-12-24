//! The layouts, as their makers and standards publish them: those that Windows has under the same
//! names, which are also in the keyboard data of Unicode's CLDR 42. A test for each is in `tests`.

/// Marks in the tables for keys that type nothing by themselves, but change the next letter.
pub const ACUTE: char = '´';
pub const GRAVE: char = 'ˋ';
pub const CIRCUMFLEX: char = 'ˆ';
pub const DIAERESIS: char = '¨';
pub const TILDE: char = '˜';

/// A layout. The rows of the tables are those of the keyboard, from the key left of 1 on: 13 keys,
/// 12, 12 (the last one is next to Enter) and 11 (the first one is left of Z, where there is one).
/// A space stands for nothing.
pub struct Layout {
    /// For settings.
    pub name: &'static str,
    /// For the bar.
    pub sign: &'static str,
    pub plain: [&'static str; 4],
    pub shift: [&'static str; 4],
    /// With AltGr, and with AltGr and Shift. If both are empty, the right Alt key is one like the left.
    pub altgr: [&'static str; 4],
    pub altgr_shift: [&'static str; 4],
    /// Keys without a letter that Caps Lock changes, by what they type.
    pub caps: &'static str,
    /// The separator of the number pad.
    pub decimal: char,
    pub thai: bool,
}

const NONE: [&str; 4] = [""; 4];

const US: Layout = Layout {
    name: "English (US)",
    sign: "EN",
    plain: ["`1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "\\zxcvbnm,./"],
    shift: ["~!@#$%^&*()_+", "QWERTYUIOP{}", "ASDFGHJKL:\"|", "|ZXCVBNM<>?"],
    altgr: NONE,
    altgr_shift: NONE,
    caps: "",
    decimal: '.',
    thai: false,
};

pub const LAYOUTS: [Layout; 9] = [
    US,
    Layout {
        name: "ไทย เกษมณี",
        sign: "ไทย",
        plain: ["_ๅ/-ภถุึคตจขช", "ๆไำพะัีรนยบล", "ฟหกดเ้่าสวงฃ", "ฃผปแอิืทมใฝ"],
        shift: ["%+๑๒๓๔ู฿๕๖๗๘๙", "๐\"ฎฑธํ๊ณฯญฐ,", "ฤฆฏโฌ็๋ษศซ.ฅ", "ฅ()ฉฮฺ์?ฒฬฦ"],
        thai: true,
        ..US
    },
    // The key next to Enter has only one sign.
    Layout {
        name: "ไทย ปัตตะโชติ",
        sign: "ปัต",
        plain: ["_=๒๓๔๕ู๗๘๙๐๑๖", "็ตยอร่ดมวแใฌ", "้ทงกัีานเไข ", " บปลหิคสะจพ"],
        shift: ["฿+\"/,?ุ_.()-%", "๊ฤๆญษึฝซถฒฯฦ", "๋ธำณ์ืผชโฆฑํ", "ํฎฏฐภัศฮฟฉฬ"],
        thai: true,
        ..US
    },
    Layout {
        name: "English (Dvorak)",
        sign: "DV",
        plain: ["`1234567890[]", "',.pyfgcrl/=", "aoeuidhtns-\\", "\\;qjkxbmwvz"],
        shift: ["~!@#$%^&*(){}", "\"<>PYFGCRL?+", "AOEUIDHTNS_|", "|:QJKXBMWVZ"],
        ..US
    },
    Layout {
        name: "English (UK)",
        sign: "UK",
        plain: ["`1234567890-=", "qwertyuiop[]", "asdfghjkl;'#", "\\zxcvbnm,./"],
        shift: ["¬!\"£$%^&*()_+", "QWERTYUIOP{}", "ASDFGHJKL:@~", "|ZXCVBNM<>?"],
        altgr: ["¦   €        ", "  é   úíó   ", "á          \\", ""],
        altgr_shift: ["", "  É   ÚÍÓ   ", "Á          |", ""],
        ..US
    },
    Layout {
        name: "Deutsch",
        sign: "DE",
        plain: ["ˆ1234567890ß´", "qwertzuiopü+", "asdfghjklöä#", "<yxcvbnm,.-"],
        shift: ["°!\"§$%&/()=?ˋ", "QWERTZUIOPÜ*", "ASDFGHJKLÖÄ'", ">YXCVBNM;:_"],
        altgr: ["  ²³   {[]}\\ ", "@ €        ~", "", "|      µ   "],
        altgr_shift: ["           ẞ ", "", "", ""],
        caps: "1234567890ß+#,.",
        decimal: ',',
        ..US
    },
    Layout {
        name: "Français",
        sign: "FR",
        plain: ["²&é\"'(-è_çà)=", "azertyuiopˆ$", "qsdfghjklmù*", "<wxcvbn,;:!"],
        shift: [" 1234567890°+", "AZERTYUIOP¨£", "QSDFGHJKLM%µ", ">WXCVBN?./§"],
        altgr: ["  ˜#{[|ˋ\\^@]}", "  €        ¤", "", ""],
        altgr_shift: NONE,
        caps: "&é\"'(-è_çà)=ˆ$ù*,;:!",
        ..US
    },
    Layout {
        name: "Español",
        sign: "ES",
        plain: ["º1234567890'¡", "qwertyuiopˋ+", "asdfghjklñ´ç", "<zxcvbnm,.-"],
        shift: ["ª!\"·$%&/()=?¿", "QWERTYUIOPˆ*", "ASDFGHJKLÑ¨Ç", ">ZXCVBNM;:_"],
        altgr: ["\\|@#˜€¬      ", "  €       []", "          {}", ""],
        altgr_shift: NONE,
        ..US
    },
    // The key left of 1 is the one that changes the way of typing, so it types nothing.
    Layout {
        name: "日本語 (106)",
        sign: "JP",
        plain: [" 1234567890-^", "qwertyuiop@[", "asdfghjkl;:]", "\\zxcvbnm,./"],
        shift: [" !\"#$%&'() =~", "QWERTYUIOP`{", "ASDFGHJKL+*}", "_ZXCVBNM<>?"],
        ..US
    },
];

/// What becomes of a letter after such a key.
pub const COMPOSED: [(char, &str, &str); 5] = [
    (GRAVE, "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
    (ACUTE, "aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
    (CIRCUMFLEX, "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
    (DIAERESIS, "aeiouyAEIOU", "äëïöüÿÄËÏÖÜ"),
    (TILDE, "anoANO", "ãñõÃÑÕ"),
];
