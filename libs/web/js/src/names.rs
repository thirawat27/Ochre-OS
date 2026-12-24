//! Names this library uses itself, as atoms with ids known when compiling.

macro_rules! names {
    ($($id:ident = $s:expr,)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms, dead_code)]
        #[repr(u32)]
        enum Ids { $($id),* }
        $(pub const $id: u32 = Ids::$id as u32;)*
        pub const ALL: &[&str] = &[$($s),*];
    };
}

names! {
    LENGTH = "length",
    PROTOTYPE = "prototype",
    CONSTRUCTOR = "constructor",
    NAME = "name",
    MESSAGE = "message",
    STACK = "stack",
    CAUSE = "cause",
    ERRORS = "errors",
    VALUE = "value",
    DONE = "done",
    NEXT = "next",
    RETURN = "return",
    THROW = "throw",
    THEN = "then",
    TO_STRING = "toString",
    VALUE_OF = "valueOf",
    TO_JSON = "toJSON",
    INDEX = "index",
    INPUT = "input",
    GROUPS = "groups",
    INDICES = "indices",
    LAST_INDEX = "lastIndex",
    GET = "get",
    SET = "set",
    WRITABLE = "writable",
    ENUMERABLE = "enumerable",
    CONFIGURABLE = "configurable",
    PROTO = "__proto__",
    ARGUMENTS = "arguments",
    CALLEE = "callee",
    RAW = "raw",
    DEFAULT = "default",
    ASYNC = "async",
    AWAIT = "await",
    YIELD = "yield",
    LET = "let",
    STATIC = "static",
    OF = "of",
    AS = "as",
    FROM = "from",
    TARGET = "target",
    META = "meta",
    UNDEFINED = "undefined",
    HAS = "has",
    DELETE_PROPERTY = "deleteProperty",
    DEFINE_PROPERTY = "defineProperty",
    OWN_KEYS = "ownKeys",
    GET_OWN = "getOwnPropertyDescriptor",
    GET_PROTO = "getPrototypeOf",
    SET_PROTO = "setPrototypeOf",
    IS_EXTENSIBLE = "isExtensible",
    PREVENT_EXTENSIONS = "preventExtensions",
    APPLY = "apply",
    CONSTRUCT = "construct",
    URL = "url",
    EXEC = "exec",
    // Hidden variables of functions; a script cannot spell these.
    H_THIS = "%this",
    H_FN = "%fn",
    H_HOME = "%home",
    H_TARGET = "%target",
    H_FIELDS = "%fields",
    H_ARGS = "%args",
    EMPTY = "",
    STAR_DEFAULT = "*default*",
}

/// The well-known symbols, in the order of their constants in `sym`.
pub const SYMBOLS: &[&str] = &[
    "iterator",
    "asyncIterator",
    "hasInstance",
    "toPrimitive",
    "toStringTag",
    "species",
    "isConcatSpreadable",
    "unscopables",
    "match",
    "matchAll",
    "replace",
    "search",
    "split",
];

/// Ids of the well-known symbols (made right after the names).
pub mod sym {
    const BASE: u32 = super::ALL.len() as u32;
    pub const ITERATOR: u32 = BASE;
    pub const ASYNC_ITERATOR: u32 = BASE + 1;
    pub const HAS_INSTANCE: u32 = BASE + 2;
    pub const TO_PRIMITIVE: u32 = BASE + 3;
    pub const TO_STRING_TAG: u32 = BASE + 4;
    pub const SPECIES: u32 = BASE + 5;
    pub const SPREADABLE: u32 = BASE + 6;
    /// The first of the five that strings ask patterns for: match, matchAll, replace, search, split.
    pub const PATTERNS: u32 = BASE + 8;
}
