//! The instructions of the stack machine and a compiled function.

use alloc::rc::Rc;
use alloc::vec::Vec;

use crate::ast::{BinOp, Ctor, Name};
use crate::value::{JsStr, Value};

/// One instruction. Comments show the operand stack before and after. Keys
/// are raw [`crate::heap::PropKey`]s, jumps are positions in the code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Nop,
    // Constants.
    Const(u32),
    Int(i32),
    Undef,
    Null,
    Bool(bool),
    Empty,
    // Operand stack.
    Pop,
    Dup,
    /// a b -> a b a b
    Dup2,
    Swap,
    /// a b c -> b c a
    RotUp,
    /// a b c -> c a b
    RotDown,
    /// a b c d -> d a b c
    RotDown4,
    // Variables. The compiler emits the `Loc` forms; those of variables that
    // closures share are turned into the `Cell` forms afterwards.
    GetLoc(u32),
    GetLocChk(u32),
    SetLoc(u32),
    SetLocChk(u32),
    InitLex(u32),
    Fresh(u32),
    GetCell(u32),
    GetCellChk(u32),
    SetCell(u32),
    SetCellChk(u32),
    NewCell(u32),
    FreshCell(u32),
    /// Wrap a parameter or `var` in a cell when the function starts.
    BoxLoc(u32),
    SetEmpty(u32),
    GetUp(u32),
    GetUpChk(u32),
    SetUp(u32),
    SetUpChk(u32),
    ThrowConst(u32),
    GetGlobal(u32),
    TypeofGlobal(u32),
    SetGlobal(u32, bool),
    /// Declarations of scripts.
    DeclVar(u32),
    DeclFn(u32),
    DeclLex(u32, bool),
    InitGlobal(u32),
    /// obj -> value true | false
    WithGet(u32),
    /// obj -> obj bool
    WithHas(u32),
    // The running function.
    This,
    Callee,
    Home,
    NewTarget,
    Arguments,
    Rest(u32),
    // Making objects.
    Closure(u32),
    Object,
    Array(u32),
    ArrayPush,
    ArrayHole,
    ArraySpread,
    /// obj v -> obj
    DefField(u32),
    /// obj k v -> obj
    DefElem,
    /// k f -> k f (an anonymous function gets the name of its key)
    NameElem,
    /// obj k f -> obj (flags: 1 getter, 2 setter, 4 enumerable)
    DefMethod(u8),
    /// obj v -> obj (`__proto__: v`)
    SetProto,
    CopyProps,
    /// v k1..kn -> obj
    ObjRest(u32),
    Regex(u32),
    TemplateObj(u32),
    // Classes.
    NewPrivate(u32),
    /// parent -> ctor proto
    Class(u32),
    /// .. target .. f -> f's home is the object that many places below it
    SetHome(u8),
    /// ctor proto f -> ctor proto
    SetFields,
    /// ctor f -> ctor (runs static fields and blocks)
    StaticInit,
    /// this f -> (runs the field initialisers of class f)
    InitFields,
    // Properties.
    GetProp(u32),
    /// obj -> obj v
    GetPropKeep(u32),
    SetProp(u32),
    /// obj v ->
    PutProp(u32),
    GetElem,
    /// obj k -> obj k v
    GetElemKeep,
    SetElem,
    PutElem,
    DelProp(u32, bool),
    DelElem(bool),
    /// obj -> f obj
    GetMethod(u32),
    /// obj k -> f obj
    GetMethodElem,
    /// this home k -> v
    GetSuper,
    /// this home k v -> v
    SetSuper,
    GetPriv,
    /// obj sym v -> v
    SetPriv,
    /// obj sym v -> obj (flags as DefMethod, 8: a method)
    DefPriv(u8),
    /// obj sym -> bool
    HasPriv,
    ToKey,
    CheckObj,
    // Operators.
    Bin(BinOp),
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    ToNumeric,
    Inc,
    Dec,
    /// Strings and values -> one string
    Concat(u32),
    // Control.
    Jump(u32),
    /// A jump back: counted, and a place where memory may be collected.
    Loop(u32),
    IfFalse(u32),
    IfTrue(u32),
    /// Keep the value and jump, or drop it.
    IfFalseKeep(u32),
    IfTrueKeep(u32),
    IfNotNullKeep(u32),
    IfDefinedKeep(u32),
    /// Drop a null or undefined value and jump, or keep it.
    IfNullish(u32),
    /// f this ->, likewise for a nullish f
    IfNullishCall(u32),
    Call(u32),
    /// f this array ->
    CallSpread,
    New(u32),
    NewSpread,
    /// parent-constructor newtarget args.. -> this
    SuperCall(u32),
    SuperSpread,
    /// fn -> parent constructor
    SuperCtor,
    Return,
    ReturnUndef,
    /// value this -> (the end of a derived constructor)
    ReturnDerived,
    PushTry(u32),
    PopTry,
    Throw,
    // Iteration.
    /// v -> iterator state
    GetIter,
    /// v -> iterator next
    GetIterSlow,
    GetAsyncIter,
    /// it st -> it st v (skipping `IterUnpack`), or a call of `next`
    ForOf(u32),
    /// it st result -> it st v
    IterUnpack(u32),
    /// it st -> it st result-of-next
    IterCallNext,
    /// it st ->
    IterClose,
    /// it st -> result-of-return or undefined
    AsyncClose,
    /// it st -> it st v
    IterStep,
    /// it st -> it st array
    IterRest,
    /// obj -> keys position
    ForInStart,
    ForIn(u32),
    // Suspending.
    InitialYield,
    Yield(u32),
    YieldStar(u32),
    Await,
    ImportCall,
    ImportMeta,
    Intrinsic(u8, u8),
    // Joined instructions.
    GetLoc2(u16, u16),
    GetLocProp(u16, u32),
    AddInt(i32),
    /// Compare, and jump if it is false.
    CmpJump(BinOp, u32),
}

/// Where a closure finds a variable of an outer function.
#[derive(Clone, Copy, Debug)]
pub enum Up {
    Local(u32),
    Outer(u32),
}

/// The text functions came from.
#[derive(Debug)]
pub struct Source {
    pub url: JsStr,
    pub text: JsStr,
    /// The text belongs to the interpreter's own library.
    pub library: bool,
}

#[derive(Debug, Default)]
pub struct Proto {
    pub name: Option<Name>,
    pub code: Vec<Op>,
    pub consts: Vec<Value>,
    pub protos: Vec<Rc<Proto>>,
    /// Cooked and raw parts of tagged templates.
    pub templates: Vec<(Vec<Option<JsStr>>, Vec<JsStr>)>,
    pub ups: Vec<Up>,
    pub params: u32,
    pub locals: u32,
    pub length: u32,
    /// All arguments are kept (`arguments`, rest parameters).
    pub keep_args: bool,
    pub strict: bool,
    pub arrow: bool,
    pub is_async: bool,
    pub gener: bool,
    pub method: bool,
    pub class: bool,
    pub ctor: Option<Ctor>,
    /// (instruction, start, end) of calls and accesses, for messages.
    pub pos: Vec<(u32, u32, u32)>,
    pub src: (u32, u32),
    pub source: Option<Rc<Source>>,
}
