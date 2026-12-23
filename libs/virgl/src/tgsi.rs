//! Translates WGSL into TGSI, the language in which virgl takes shaders.
//!
//! `naga` reads the WGSL, and what it makes of it is written down here as instructions. TGSI has
//! no functions that the host would accept, so calls are put in place. A value lives in one
//! register for each number or vector it consists of; registers of a block are free again after it.
//!
//! What is not known gives an error, and then the caller draws in another way. It never guesses.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

use naga::{
    AddressSpace, BinaryOperator as Bin, Block, BuiltIn, Expression as Ex, Function, Handle, ImageQuery, Literal, MathFunction as Math, Module,
    RelationalFunction, SampleLevel, ScalarKind as Kind, ShaderStage, Statement as St, Type, TypeInner, UnaryOperator,
    valid::{Capabilities, FunctionInfo, ModuleInfo, ValidationFlags, Validator},
};

pub type Result<T> = std::result::Result<T, String>;

/// Where a resource of WGSL is: its group and its number in it.
pub type Place = (u32, u32);

/// WGSL that was read and checked.
pub struct Source {
    module: Module,
    info: ModuleInfo,
}

/// A shader for the host, and where it expects its resources: the slot of each is its place in the
/// list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shader {
    pub text: String,
    /// Bound as constant buffers from 1 on. The one at 0 has the number of the first instance.
    pub uniforms: Vec<Place>,
    pub buffers: Vec<Place>,
    /// Each texture with the sampler that reads it.
    pub textures: Vec<(Place, Option<Place>)>,
}

impl Source {
    pub fn read(wgsl: &str) -> Result<Self> {
        let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
        let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module).map_err(|e| format!("{e:?}"))?;
        Ok(Self { module, info })
    }

    /// The shader with this name.
    pub fn translate(&self, entry: &str) -> Result<Shader> {
        let at = self.module.entry_points.iter().position(|e| e.name == entry).ok_or_else(|| format!("no shader {entry}"))?;
        Writer::new(self, at).write()
    }
}

/// A register file and the number in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reg {
    Temp(u32),
    Fixed(u32),
    In(u32),
    System(u32),
    Constant(u32, u32),
}

/// Up to four numbers in a register: which of its parts they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
    reg: Reg,
    of: [u8; 4],
    negative: bool,
}

impl Part {
    fn new(reg: Reg) -> Self {
        Self { reg, of: [0, 1, 2, 3], negative: false }
    }

    /// One number, in all four places.
    fn at(self, i: usize) -> Self {
        Self { of: [self.of[i]; 4], ..self }
    }
}

impl std::fmt::Display for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        match self.reg {
            Reg::Temp(n) => write!(f, "TEMP[{n}]")?,
            Reg::Fixed(n) => write!(f, "IMM[{n}]")?,
            Reg::In(n) => write!(f, "IN[{n}]")?,
            Reg::System(n) => write!(f, "SV[{n}]")?,
            Reg::Constant(b, n) => write!(f, "CONST[{b}][{n}]")?,
        }
        f.write_str(".")?;
        self.of.iter().try_for_each(|&i| write!(f, "{}", b"xyzw"[i as usize & 3] as char))
    }
}

#[derive(Clone, Debug)]
enum Pointer {
    /// A variable of a function: its registers, and the one number that is meant.
    Local {
        parts: Vec<Part>,
        ty: Handle<Type>,
        number: Option<u8>,
    },
    /// Bytes of a storage buffer from `base` (if any) plus `offset`.
    Buffer {
        slot: u32,
        base: Option<Part>,
        offset: u32,
        ty: Handle<Type>,
        number: Option<u8>,
    },
    Uniform {
        slot: u32,
        offset: u32,
        ty: Handle<Type>,
        number: Option<u8>,
    },
}

#[derive(Clone, Debug)]
enum Value {
    Parts(Vec<Part>),
    Pointer(Pointer),
    Image(Place),
    Sampler(Place),
}

/// What a block does about leaving its function.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leaves {
    Never,
    Perhaps,
    Always,
}

fn leaves(block: &Block) -> Leaves {
    let mut all = Leaves::Never;
    for s in block {
        match leaves_by(s) {
            Leaves::Always => return Leaves::Always,
            Leaves::Perhaps => all = Leaves::Perhaps,
            Leaves::Never => {}
        }
    }
    all
}

fn leaves_by(s: &St) -> Leaves {
    let together = |all: Vec<Leaves>| {
        if all.iter().all(|&l| l == Leaves::Always) {
            Leaves::Always
        } else if all.iter().all(|&l| l == Leaves::Never) {
            Leaves::Never
        } else {
            Leaves::Perhaps
        }
    };
    match s {
        St::Return { .. } => Leaves::Always,
        St::Block(b) => leaves(b),
        St::If { accept, reject, .. } => together(vec![leaves(accept), leaves(reject)]),
        St::Switch { cases, .. } => together(cases.iter().map(|c| leaves(&c.body)).collect()),
        St::Loop { body, continuing, .. } if leaves(body) != Leaves::Never || leaves(continuing) != Leaves::Never => Leaves::Perhaps,
        _ => Leaves::Never,
    }
}

/// A function while it is put in place.
struct Frame<'a> {
    function: &'a Function,
    info: &'a FunctionInfo,
    values: HashMap<Handle<Ex>, Value>,
    arguments: Vec<Value>,
    locals: HashMap<Handle<naga::LocalVariable>, Vec<Part>>,
    result: Vec<Part>,
    /// Set once the function was left, if that can happen in the middle.
    left: Option<Part>,
    /// Loops around the present place, within the function.
    loops: u32,
}

struct Writer<'a> {
    source: &'a Source,
    entry: &'a naga::EntryPoint,
    at: usize,
    code: String,
    lines: u32,
    head: String,
    fixed: Vec<[u32; 4]>,
    /// Registers in use, and the most there ever were.
    used: u32,
    most: u32,
    depth: u32,
    shader: Shader,
    /// Vectors that are read of each uniform.
    uniform_sizes: BTreeMap<u32, u32>,
    /// Buffers that are written.
    written: BTreeSet<u32>,
}

/// More than any shader of an interface needs. It stops ones that would keep the host busy.
const MAX_LINES: u32 = 60_000;
const MAX_DEPTH: u32 = 32;

impl<'a> Writer<'a> {
    fn new(source: &'a Source, at: usize) -> Self {
        Self {
            source,
            entry: &source.module.entry_points[at],
            at,
            code: String::new(),
            lines: 0,
            head: String::new(),
            fixed: Vec::new(),
            used: 0,
            most: 0,
            depth: 0,
            shader: Shader::default(),
            uniform_sizes: BTreeMap::new(),
            written: BTreeSet::new(),
        }
    }

    // ---- Writing ----

    fn line(&mut self, text: std::fmt::Arguments<'_>) {
        let _ = writeln!(self.code, "{:3}: {text}", self.lines);
        self.lines += 1;
    }

    /// `op to, from…`, for the first `count` numbers.
    fn op(&mut self, op: &str, to: Part, count: usize, from: &[Part]) {
        let mask: String = to.of[..count].iter().map(|&i| b"xyzw"[i as usize & 3] as char).collect();
        let Reg::Temp(n) = to.reg else { return };
        // A source has to have each number in the place where it is written to.
        let from: String = from
            .iter()
            .map(|p| {
                let mut placed = *p;
                for (i, &place) in to.of[..count].iter().enumerate() {
                    placed.of[place as usize] = p.of[i];
                }
                format!(", {placed}")
            })
            .collect();
        self.line(format_args!("{op} TEMP[{n}].{mask}{from}"));
    }

    fn new_part(&mut self) -> Part {
        self.used += 1;
        self.most = self.most.max(self.used);
        Part::new(Reg::Temp(self.used - 1))
    }

    /// `op` into a new register.
    fn make(&mut self, op: &str, count: usize, from: &[Part]) -> Part {
        let to = self.new_part();
        self.op(op, to, count, from);
        to
    }

    /// An operation that only knows single numbers, for each of `count`.
    fn each(&mut self, op: &str, count: usize, from: &[Part]) -> Part {
        let to = self.new_part();
        for i in 0..count {
            let single: Vec<Part> = from.iter().map(|p| p.at(i)).collect();
            self.op(op, to.at(i), 1, &single);
        }
        to
    }

    /// Numbers that never change, given by their bits.
    fn bits(&mut self, v: &[u32]) -> Part {
        let mut row = [0; 4];
        row[..v.len()].copy_from_slice(v);
        if v.len() == 1 {
            row = [v[0]; 4];
        }
        let n = self.fixed.iter().position(|r| *r == row).unwrap_or_else(|| {
            self.fixed.push(row);
            self.fixed.len() - 1
        });
        Part::new(Reg::Fixed(n as u32))
    }

    fn number(&mut self, v: f32) -> Part {
        self.bits(&[v.to_bits()])
    }

    // ---- Types ----

    fn inner(&self, ty: Handle<Type>) -> &'a TypeInner {
        &self.source.module.types[ty].inner
    }

    /// The numbers and vectors that a type consists of: how many numbers, and where in memory.
    fn pieces(&self, ty: Handle<Type>, at: u32, out: &mut Vec<(usize, u32)>) -> Result<()> {
        match self.inner(ty) {
            TypeInner::Scalar(s) if s.width == 4 || s.kind == Kind::Bool => out.push((1, at)),
            TypeInner::Vector { size, scalar } if scalar.width == 4 || scalar.kind == Kind::Bool => out.push((*size as usize, at)),
            TypeInner::Struct { members, .. } => {
                for m in members {
                    self.pieces(m.ty, at + m.offset, out)?;
                }
            }
            other => return Err(format!("values of the type {other:?}")),
        }
        Ok(())
    }

    fn pieces_of(&self, ty: Handle<Type>) -> Result<Vec<(usize, u32)>> {
        let mut out = Vec::new();
        self.pieces(ty, 0, &mut out)?;
        Ok(out)
    }

    /// Which pieces the member of a struct has.
    fn member(&self, ty: Handle<Type>, index: u32) -> Result<(usize, usize)> {
        let TypeInner::Struct { members, .. } = self.inner(ty) else { return Err("a member of something that has none".into()) };
        let mut first = 0;
        for m in &members[..index as usize] {
            first += self.pieces_of(m.ty)?.len();
        }
        Ok((first, self.pieces_of(members[index as usize].ty)?.len()))
    }

    /// Kind and number of what an expression gives, for numbers and vectors.
    fn shape(&self, f: &Frame<'a>, e: Handle<Ex>) -> Result<(Kind, usize)> {
        match f.info[e].ty.inner_with(&self.source.module.types) {
            TypeInner::Scalar(s) => Ok((s.kind, 1)),
            TypeInner::Vector { size, scalar } => Ok((scalar.kind, *size as usize)),
            other => Err(format!("a calculation with the type {other:?}")),
        }
    }

    // ---- Expressions ----

    fn parts(&mut self, f: &mut Frame<'a>, e: Handle<Ex>) -> Result<Vec<Part>> {
        match self.value(f, e)? {
            Value::Parts(p) => Ok(p),
            other => Err(format!("{other:?} as a value")),
        }
    }

    /// The register of a number or vector.
    fn part(&mut self, f: &mut Frame<'a>, e: Handle<Ex>) -> Result<Part> {
        self.parts(f, e)?.first().copied().ok_or_else(|| "an empty value".into())
    }

    fn value(&mut self, f: &mut Frame<'a>, e: Handle<Ex>) -> Result<Value> {
        if let Some(v) = f.values.get(&e) {
            return Ok(v.clone());
        }
        // What naga does not emit costs nothing, so it is made where it is used.
        let v = match &f.function.expressions[e] {
            Ex::FunctionArgument(i) => f.arguments[*i as usize].clone(),
            Ex::LocalVariable(l) => Value::Pointer(Pointer::Local { parts: f.locals[l].clone(), ty: f.function.local_variables[*l].ty, number: None }),
            Ex::GlobalVariable(g) => self.global(*g)?,
            Ex::Literal(_) | Ex::Constant(_) | Ex::ZeroValue(_) => Value::Parts(self.constant(&f.function.expressions, e)?),
            other => return Err(format!("{other:?} before it was made")),
        };
        f.values.insert(e, v.clone());
        Ok(v)
    }

    fn constant(&mut self, all: &naga::Arena<Ex>, e: Handle<Ex>) -> Result<Vec<Part>> {
        let rows = self.constant_bits(all, e)?;
        Ok(rows.iter().map(|r| self.bits(r)).collect())
    }

    fn constant_bits(&self, all: &naga::Arena<Ex>, e: Handle<Ex>) -> Result<Vec<Vec<u32>>> {
        let module = &self.source.module;
        Ok(match &all[e] {
            Ex::Literal(l) => vec![vec![match *l {
                Literal::F32(v) => v.to_bits(),
                Literal::U32(v) => v,
                Literal::I32(v) => v as u32,
                Literal::Bool(v) => {
                    if v {
                        !0
                    } else {
                        0
                    }
                }
                other => return Err(format!("the number {other:?}")),
            }]],
            Ex::Constant(c) => self.constant_bits(&module.global_expressions, module.constants[*c].init)?,
            Ex::ZeroValue(ty) => self.pieces_of(*ty)?.iter().map(|(n, _)| vec![0; *n]).collect(),
            Ex::Splat { size, value } => vec![vec![self.constant_bits(all, *value)?[0][0]; *size as usize]],
            Ex::Compose { ty, components } => {
                let parts: Vec<Vec<u32>> = components.iter().map(|c| self.constant_bits(all, *c)).collect::<Result<Vec<_>>>()?.into_iter().flatten().collect();
                if let TypeInner::Vector { .. } = self.inner(*ty) { vec![parts.concat()] } else { parts }
            }
            other => return Err(format!("the constant {other:?}")),
        })
    }

    /// The slot of a resource among those of its kind.
    fn slot(list: &mut Vec<Place>, place: Place) -> u32 {
        list.iter().position(|p| *p == place).unwrap_or_else(|| {
            list.push(place);
            list.len() - 1
        }) as u32
    }

    fn global(&mut self, g: Handle<naga::GlobalVariable>) -> Result<Value> {
        let v = &self.source.module.global_variables[g];
        let b = v.binding.as_ref().ok_or("a global variable that is no resource")?;
        let place = (b.group, b.binding);
        Ok(match (&v.space, self.inner(v.ty)) {
            (AddressSpace::Uniform, _) => {
                Value::Pointer(Pointer::Uniform { slot: Self::slot(&mut self.shader.uniforms, place) + 1, offset: 0, ty: v.ty, number: None })
            }
            (AddressSpace::Storage { .. }, _) => {
                Value::Pointer(Pointer::Buffer { slot: Self::slot(&mut self.shader.buffers, place), base: None, offset: 0, ty: v.ty, number: None })
            }
            (
                AddressSpace::Handle,
                TypeInner::Image { dim: naga::ImageDimension::D2, arrayed: false, class: naga::ImageClass::Sampled { kind: Kind::Float, multi: false } },
            ) => Value::Image(place),
            (AddressSpace::Handle, TypeInner::Sampler { comparison: false }) => Value::Sampler(place),
            (space, ty) => return Err(format!("a global variable in {space:?} of the type {ty:?}")),
        })
    }

    /// The slot in which a texture is, together with its sampler.
    fn texture(&mut self, f: &mut Frame<'a>, image: Handle<Ex>, sampler: Option<Handle<Ex>>) -> Result<u32> {
        let Value::Image(place) = self.value(f, image)? else { return Err("a texture that is chosen while it runs".into()) };
        let with = match sampler.map(|s| self.value(f, s)).transpose()? {
            Some(Value::Sampler(s)) => Some(s),
            Some(_) => return Err("a sampler that is chosen while it runs".into()),
            None => None,
        };
        let list = &mut self.shader.textures;
        let i = list.iter().position(|(p, s)| *p == place && (s.is_none() || with.is_none() || *s == with)).unwrap_or_else(|| {
            list.push((place, None));
            list.len() - 1
        });
        list[i].1 = list[i].1.or(with);
        Ok(i as u32)
    }

    fn load(&mut self, p: &Pointer) -> Result<Vec<Part>> {
        match p {
            Pointer::Local { parts, ty, number } => {
                let pieces = self.pieces_of(*ty)?;
                let pieces = if number.is_some() { vec![(1, 0)] } else { pieces };
                // The variable can change before the value is used.
                Ok(parts.iter().zip(pieces).map(|(p, (n, _))| self.make("MOV", n, &[number.map_or(*p, |i| p.at(i as usize))])).collect())
            }
            Pointer::Buffer { slot, base, offset, ty, number } => {
                let mut out = Vec::new();
                for (n, at) in self.pieces_to_read(*ty, *number)? {
                    let to = self.new_part();
                    let from = self.address(*base, offset + at);
                    let (Reg::Temp(t), mask) = (to.reg, &"xyzw"[..n]) else { continue };
                    self.line(format_args!("LOAD TEMP[{t}].{mask}, BUFFER[{slot}], {from}"));
                    out.push(to);
                }
                Ok(out)
            }
            Pointer::Uniform { slot, offset, ty, number } => {
                let mut out = Vec::new();
                for (n, at) in self.pieces_to_read(*ty, *number)? {
                    let at = offset + at;
                    let (row, first) = (at / 16, at % 16 / 4);
                    if first as usize + n > 4 {
                        return Err("a uniform that crosses a boundary".into());
                    }
                    let size = self.uniform_sizes.entry(*slot).or_default();
                    *size = (*size).max(row + 1);
                    let last = first as u8 + n as u8 - 1;
                    out.push(Part { reg: Reg::Constant(*slot, row), of: [0, 1, 2, 3].map(|i| (first as u8 + i).min(last)), negative: false });
                }
                Ok(out)
            }
        }
    }

    fn pieces_to_read(&self, ty: Handle<Type>, number: Option<u8>) -> Result<Vec<(usize, u32)>> {
        Ok(if number.is_some() { vec![(1, 0)] } else { self.pieces_of(ty)? })
    }

    /// The register that has an address in a buffer.
    fn address(&mut self, base: Option<Part>, offset: u32) -> Part {
        let offset_part = self.bits(&[offset]);
        match base {
            Some(b) if offset == 0 => b,
            Some(b) => self.make("UADD", 1, &[b, offset_part]).at(0),
            None => offset_part,
        }
    }

    fn store(&mut self, p: &Pointer, v: &[Part]) -> Result<()> {
        match p {
            Pointer::Local { parts, number: Some(i), .. } => self.op("MOV", parts[0].at(*i as usize), 1, &[v[0]]),
            Pointer::Local { parts, ty, number: None } => {
                for ((to, from), (n, _)) in parts.iter().zip(v).zip(self.pieces_of(*ty)?) {
                    self.op("MOV", *to, n, &[*from]);
                }
            }
            Pointer::Buffer { slot, base, offset, ty, number } => {
                self.written.insert(*slot);
                for ((n, at), from) in self.pieces_to_read(*ty, *number)?.into_iter().zip(v) {
                    let to = self.address(*base, offset + at);
                    self.line(format_args!("STORE BUFFER[{slot}].{}, {to}, {from}", &"xyzw"[..n]));
                }
            }
            Pointer::Uniform { .. } => return Err("writing to a uniform".into()),
        }
        Ok(())
    }

    /// A member or a part of what a pointer points to.
    fn step(&mut self, p: Pointer, index: u32) -> Result<Pointer> {
        let ty = match &p {
            Pointer::Local { ty, .. } | Pointer::Buffer { ty, .. } | Pointer::Uniform { ty, .. } => *ty,
        };
        let (next, more, number) = match self.inner(ty) {
            TypeInner::Struct { members, .. } => (members[index as usize].ty, members[index as usize].offset, None),
            TypeInner::Vector { .. } => (ty, index * 4, Some(index as u8)),
            TypeInner::Array { base, stride, .. } => (*base, index * stride, None),
            other => return Err(format!("a part of {other:?}")),
        };
        Ok(match p {
            Pointer::Local { parts, .. } if number.is_none() => {
                let (first, count) = self.member(ty, index)?;
                Pointer::Local { parts: parts[first..first + count].to_vec(), ty: next, number: None }
            }
            Pointer::Local { parts, .. } => Pointer::Local { parts, ty: next, number },
            Pointer::Buffer { slot, base, offset, .. } => Pointer::Buffer { slot, base, offset: offset + more, ty: next, number },
            Pointer::Uniform { slot, offset, .. } => Pointer::Uniform { slot, offset: offset + more, ty: next, number },
        })
    }

    fn evaluate(&mut self, f: &mut Frame<'a>, e: Handle<Ex>) -> Result<Value> {
        let one = |p: Part| Ok(Value::Parts(vec![p]));
        match &f.function.expressions[e] {
            Ex::Compose { ty, components } => {
                let vector = matches!(self.inner(*ty), TypeInner::Vector { .. });
                if !vector {
                    let mut all = Vec::new();
                    for c in components {
                        all.extend(self.parts(f, *c)?);
                    }
                    return Ok(Value::Parts(all));
                }
                let mut numbers = Vec::new();
                for c in components {
                    let n = self.shape(f, *c)?.1;
                    let p = self.part(f, *c)?;
                    numbers.extend((0..n).map(|i| p.at(i)));
                }
                // Numbers of one register only change their places.
                let first = numbers[0];
                if numbers.iter().all(|p| (p.reg, p.negative) == (first.reg, first.negative)) {
                    let of = [0, 1, 2, 3].map(|i| numbers[i.min(numbers.len() - 1)].of[0]);
                    return one(Part { of, ..first });
                }
                let to = self.new_part();
                for (i, p) in numbers.into_iter().enumerate() {
                    self.op("MOV", to.at(i), 1, &[p]);
                }
                one(to)
            }
            Ex::Splat { value, .. } => one(self.part(f, *value)?.at(0)),
            Ex::Swizzle { vector, pattern, .. } => {
                let p = self.part(f, *vector)?;
                one(Part { of: pattern.map(|c| p.of[c as usize]), ..p })
            }
            Ex::AccessIndex { base, index } => match self.value(f, *base)? {
                Value::Pointer(p) => Ok(Value::Pointer(self.step(p, *index)?)),
                Value::Parts(p) => match f.info[*base].ty.inner_with(&self.source.module.types) {
                    TypeInner::Vector { .. } => one(p[0].at(*index as usize)),
                    TypeInner::Struct { .. } => {
                        let ty = f.info[*base].ty.handle().ok_or("a struct without a name")?;
                        let (first, count) = self.member(ty, *index)?;
                        Ok(Value::Parts(p[first..first + count].to_vec()))
                    }
                    other => Err(format!("a part of a value of the type {other:?}")),
                },
                other => Err(format!("a part of {other:?}")),
            },
            Ex::Access { base, index } => {
                let Value::Pointer(Pointer::Buffer { slot, base, offset, ty, .. }) = self.value(f, *base)? else {
                    return Err("an index into something that is no buffer".into());
                };
                let TypeInner::Array { base: element, stride, .. } = self.inner(ty) else { return Err("an index into something that is no list".into()) };
                let (index, stride) = (self.part(f, *index)?, self.bits(&[*stride]));
                let at = match base {
                    Some(b) => self.make("UMAD", 1, &[index, stride, b]),
                    None => self.make("UMUL", 1, &[index, stride]),
                };
                Ok(Value::Pointer(Pointer::Buffer { slot, base: Some(at.at(0)), offset, ty: *element, number: None }))
            }
            Ex::Load { pointer } => match self.value(f, *pointer)? {
                Value::Pointer(p) => Ok(Value::Parts(self.load(&p)?)),
                other => Err(format!("reading {other:?}")),
            },
            Ex::ImageSample { image, sampler, gather: None, coordinate, array_index: None, offset: None, level, depth_ref: None, clamp_to_edge: false } => {
                let level = match level {
                    SampleLevel::Zero => self.number(0.0),
                    SampleLevel::Exact(l) => self.part(f, *l)?,
                    other => return Err(format!("reading a texture with {other:?}")),
                };
                let slot = self.texture(f, *image, Some(*sampler))?;
                let at = self.part(f, *coordinate)?;
                let from = self.with_fourth(at, level);
                let to = self.new_part();
                if let Reg::Temp(t) = to.reg {
                    self.line(format_args!("TXL TEMP[{t}], {from}, SAMP[{slot}], 2D"));
                }
                one(to)
            }
            Ex::ImageLoad { image, coordinate, array_index: None, sample: None, level } => {
                let level = match level {
                    Some(l) => self.part(f, *l)?,
                    None => self.bits(&[0]),
                };
                let slot = self.texture(f, *image, None)?;
                let at = self.part(f, *coordinate)?;
                let from = self.with_fourth(at, level);
                let to = self.new_part();
                if let Reg::Temp(t) = to.reg {
                    self.line(format_args!("TXF TEMP[{t}], {from}, SAMP[{slot}], 2D"));
                }
                one(to)
            }
            Ex::ImageQuery { image, query } => {
                let (level, place) = match query {
                    ImageQuery::Size { level } => (level.map(|l| self.part(f, l)).transpose()?, 0),
                    ImageQuery::NumLevels => (None, 3),
                    other => return Err(format!("asking a texture for {other:?}")),
                };
                let level = level.unwrap_or_else(|| self.bits(&[0]));
                let slot = self.texture(f, *image, None)?;
                let to = self.new_part();
                if let Reg::Temp(t) = to.reg {
                    self.line(format_args!("TXQ TEMP[{t}], {}, SAMP[{slot}], 2D", level.at(0)));
                }
                one(if place == 0 { to } else { to.at(place) })
            }
            Ex::Unary { op, expr } => {
                let ((kind, n), p) = (self.shape(f, *expr)?, self.part(f, *expr)?);
                match (op, kind) {
                    (UnaryOperator::Negate, Kind::Float) => one(Part { negative: !p.negative, ..p }),
                    (UnaryOperator::Negate, _) => one(self.make("INEG", n, &[p])),
                    (UnaryOperator::LogicalNot | UnaryOperator::BitwiseNot, _) => one(self.make("NOT", n, &[p])),
                }
            }
            Ex::Binary { op, left, right } => {
                let ((kind, l), (_, r)) = (self.shape(f, *left)?, self.shape(f, *right)?);
                let n = l.max(r);
                let wide = |p: Part, count: usize| if count < n { p.at(0) } else { p };
                let (a, b) = (wide(self.part(f, *left)?, l), wide(self.part(f, *right)?, r));
                one(self.binary(*op, kind, n, a, b)?)
            }
            Ex::Select { condition, accept, reject } => {
                let n = self.shape(f, *accept)?.1;
                let single = self.shape(f, *condition)?.1 == 1;
                let c = self.part(f, *condition)?;
                let (a, b) = (self.part(f, *accept)?, self.part(f, *reject)?);
                let (a, b) = (self.plain(a, n), self.plain(b, n));
                one(self.make("UCMP", n, &[if single { c.at(0) } else { c }, a, b]))
            }
            Ex::Relational { fun, argument } => {
                let ((_, n), p) = (self.shape(f, *argument)?, self.part(f, *argument)?);
                let op = match fun {
                    RelationalFunction::Any => "OR",
                    RelationalFunction::All => "AND",
                    other => return Err(format!("{other:?}")),
                };
                let mut all = p.at(0);
                for i in 1..n {
                    all = self.make(op, 1, &[all, p.at(i)]).at(0);
                }
                one(all)
            }
            Ex::Math { fun, arg, arg1, arg2, .. } => {
                let (kind, n) = self.shape(f, *arg)?;
                let mut from = vec![self.part(f, *arg)?];
                for a in [arg1, arg2].into_iter().flatten() {
                    let single = self.shape(f, *a)?.1 < n;
                    let p = self.part(f, *a)?;
                    from.push(if single { p.at(0) } else { p });
                }
                one(self.math(*fun, kind, n, &from)?)
            }
            Ex::As { expr, target } => {
                let ((kind, n), p) = (self.shape(f, *expr)?, self.part(f, *expr)?);
                let op = match (kind, target.kind) {
                    (a, b) if a == b => return one(p),
                    (Kind::Sint, Kind::Uint) | (Kind::Uint, Kind::Sint) => return one(p),
                    (Kind::Float, Kind::Sint) => "F2I",
                    (Kind::Float, Kind::Uint) => "F2U",
                    (Kind::Sint, Kind::Float) => "I2F",
                    (Kind::Uint, Kind::Float) => "U2F",
                    (Kind::Bool, Kind::Float) => {
                        let v = self.number(1.0);
                        return one(self.make("AND", n, &[p, v]));
                    }
                    (Kind::Bool, Kind::Sint | Kind::Uint) => {
                        let v = self.bits(&[1]);
                        return one(self.make("AND", n, &[p, v]));
                    }
                    (Kind::Sint | Kind::Uint, Kind::Bool) => {
                        let v = self.bits(&[0]);
                        return one(self.make("USNE", n, &[p, v]));
                    }
                    (a, b) => return Err(format!("{a:?} as {b:?}")),
                };
                one(self.make(op, n, &[p]))
            }
            // Registers do not know what is in them.
            Ex::Bitcast { expr, .. } => {
                let (p, n) = (self.part(f, *expr)?, self.shape(f, *expr)?.1);
                one(self.plain(p, n))
            }
            other => Err(format!("{other:?}")),
        }
    }

    /// Integer operations would take a minus sign for that of an integer.
    fn plain(&mut self, p: Part, n: usize) -> Part {
        if p.negative { self.make("MOV", n, &[p]) } else { p }
    }

    /// Two numbers and a fourth one, as texture instructions want them.
    fn with_fourth(&mut self, at: Part, fourth: Part) -> Part {
        let to = self.new_part();
        self.op("MOV", to, 2, &[at]);
        self.op("MOV", to.at(3), 1, &[fourth.at(0)]);
        to
    }

    fn binary(&mut self, op: Bin, kind: Kind, n: usize, a: Part, b: Part) -> Result<Part> {
        let (float, signed) = (kind == Kind::Float, kind == Kind::Sint);
        let pick = |of_float: &'static str, of_signed: &'static str, of_unsigned: &'static str| {
            if float {
                of_float
            } else if signed {
                of_signed
            } else {
                of_unsigned
            }
        };
        // Those that TGSI lacks are others with their sides changed.
        let (op, a, b) = match op {
            Bin::Add => (pick("ADD", "UADD", "UADD"), a, b),
            Bin::Subtract if float => ("ADD", a, Part { negative: !b.negative, ..b }),
            Bin::Subtract => {
                let minus = self.make("INEG", n, &[b]);
                ("UADD", a, minus)
            }
            Bin::Multiply => (pick("MUL", "UMUL", "UMUL"), a, b),
            Bin::Divide => (pick("DIV", "IDIV", "UDIV"), a, b),
            Bin::Modulo if float => {
                let q = self.make("DIV", n, &[a, b]);
                let whole = self.make("TRUNC", n, &[q]);
                return Ok(self.make("MAD", n, &[Part { negative: true, ..whole }, b, a]));
            }
            Bin::Modulo => (pick("", "MOD", "UMOD"), a, b),
            Bin::Equal => (pick("FSEQ", "USEQ", "USEQ"), a, b),
            Bin::NotEqual => (pick("FSNE", "USNE", "USNE"), a, b),
            Bin::Less => (pick("FSLT", "ISLT", "USLT"), a, b),
            Bin::GreaterEqual => (pick("FSGE", "ISGE", "USGE"), a, b),
            Bin::Greater => (pick("FSLT", "ISLT", "USLT"), b, a),
            Bin::LessEqual => (pick("FSGE", "ISGE", "USGE"), b, a),
            Bin::And | Bin::LogicalAnd => ("AND", a, b),
            Bin::InclusiveOr | Bin::LogicalOr => ("OR", a, b),
            Bin::ExclusiveOr => ("XOR", a, b),
            Bin::ShiftLeft => ("SHL", a, b),
            Bin::ShiftRight => (if signed { "ISHR" } else { "USHR" }, a, b),
        };
        Ok(self.make(op, n, &[a, b]))
    }

    fn dot(&mut self, n: usize, a: Part, b: Part) -> Part {
        let op = ["MUL", "DP2", "DP3", "DP4"][n - 1];
        self.make(op, 1, &[a, b]).at(0)
    }

    fn math(&mut self, fun: Math, kind: Kind, n: usize, v: &[Part]) -> Result<Part> {
        let a = v[0];
        let minus = |p: Part| Part { negative: !p.negative, ..p };
        let limits = match kind {
            Kind::Float => ["MIN", "MAX"],
            Kind::Sint => ["IMIN", "IMAX"],
            _ => ["UMIN", "UMAX"],
        };
        match fun {
            Math::Min => return Ok(self.make(limits[0], n, &[a, v[1]])),
            Math::Max => return Ok(self.make(limits[1], n, &[a, v[1]])),
            Math::Clamp => {
                let low = self.make(limits[1], n, &[a, v[1]]);
                return Ok(self.make(limits[0], n, &[low, v[2]]));
            }
            Math::Abs if kind == Kind::Sint => return Ok(self.make("IABS", n, &[a])),
            _ if kind != Kind::Float => return Err(format!("{fun:?} of {kind:?}")),
            _ => {}
        }
        Ok(match fun {
            Math::Abs => self.make("MAX", n, &[a, minus(a)]),
            Math::Saturate => self.make("MOV_SAT", n, &[a]),
            Math::Floor => self.make("FLR", n, &[a]),
            Math::Ceil => self.make("CEIL", n, &[a]),
            Math::Trunc => self.make("TRUNC", n, &[a]),
            Math::Round => self.make("ROUND", n, &[a]),
            Math::Fract => self.make("FRC", n, &[a]),
            Math::Sin => self.each("SIN", n, &[a]),
            Math::Cos => self.each("COS", n, &[a]),
            Math::Sqrt => self.each("SQRT", n, &[a]),
            Math::InverseSqrt => self.each("RSQ", n, &[a]),
            Math::Log2 => self.each("LG2", n, &[a]),
            Math::Exp2 => self.each("EX2", n, &[a]),
            Math::Exp => {
                let by = self.number(std::f32::consts::LOG2_E);
                let e = self.make("MUL", n, &[a, by]);
                self.each("EX2", n, &[e])
            }
            Math::Log => {
                let l = self.each("LG2", n, &[a]);
                let by = self.number(std::f32::consts::LN_2);
                self.make("MUL", n, &[l, by])
            }
            Math::Pow => self.each("POW", n, &[a, v[1]]),
            Math::Mix => self.make("LRP", n, &[v[2], v[1], a]),
            Math::Fma => self.make("MAD", n, &[a, v[1], v[2]]),
            Math::Dot => self.dot(n, a, v[1]),
            Math::Length => {
                let d = self.dot(n, a, a);
                self.each("SQRT", 1, &[d]).at(0)
            }
            Math::Distance => {
                let way = self.make("ADD", n, &[a, minus(v[1])]);
                let d = self.dot(n, way, way);
                self.each("SQRT", 1, &[d]).at(0)
            }
            Math::Normalize => {
                let d = self.dot(n, a, a);
                let by = self.each("RSQ", 1, &[d]).at(0);
                self.make("MUL", n, &[a, by])
            }
            Math::Step => {
                let on = self.make("FSGE", n, &[v[1], a]);
                let one = self.number(1.0);
                self.make("AND", n, &[on, one])
            }
            Math::SmoothStep => {
                let long = self.make("ADD", n, &[v[1], minus(a)]);
                let way = self.make("ADD", n, &[v[2], minus(a)]);
                let t = self.make("DIV_SAT", n, &[way, long]);
                let (two, three) = (self.number(-2.0), self.number(3.0));
                let bend = self.make("MAD", n, &[t, two, three]);
                let square = self.make("MUL", n, &[t, t]);
                self.make("MUL", n, &[square, bend])
            }
            Math::Atan2 => self.each_angle(n, a, v[1]),
            other => return Err(format!("{other:?}")),
        })
    }

    /// The angle of a direction, exact to 0.0003.
    fn each_angle(&mut self, n: usize, y: Part, x: Part) -> Part {
        use std::f32::consts::{FRAC_PI_2, PI};
        let minus = |p: Part| Part { negative: !p.negative, ..p };
        let (ax, ay) = (self.make("MAX", n, &[x, minus(x)]), self.make("MAX", n, &[y, minus(y)]));
        let (small, large) = (self.make("MIN", n, &[ax, ay]), self.make("MAX", n, &[ax, ay]));
        let least = self.number(1e-20);
        let large = self.make("MAX", n, &[large, least]);
        let t = self.make("DIV", n, &[small, large]);
        let s = self.make("MUL", n, &[t, t]);
        let [c0, c1, c2] = [-0.046_496_473, 0.159_314_22, -0.327_622_77].map(|c| self.number(c));
        let r = self.make("MAD", n, &[s, c0, c1]);
        let r = self.make("MAD", n, &[r, s, c2]);
        let r = self.make("MUL", n, &[r, s]);
        let r = self.make("MAD", n, &[r, t, t]);
        let (zero, quarter, half) = (self.number(0.0), self.number(FRAC_PI_2), self.number(PI));
        let steep = self.make("FSLT", n, &[ax, ay]);
        let other = self.make("ADD", n, &[quarter, minus(r)]);
        let r = self.make("UCMP", n, &[steep, other, r]);
        let left = self.make("FSLT", n, &[x, zero]);
        let other = self.make("ADD", n, &[half, minus(r)]);
        let r = self.make("UCMP", n, &[left, other, r]);
        let below = self.make("FSLT", n, &[y, zero]);
        let other = self.make("MOV", n, &[minus(r)]);
        self.make("UCMP", n, &[below, other, r])
    }

    // ---- Statements ----

    /// Writes a block. Registers that it takes are free again afterwards.
    fn block(&mut self, f: &mut Frame<'a>, block: &'a [St]) -> Result<()> {
        let before = self.used;
        self.statements(f, block)?;
        self.used = before;
        Ok(())
    }

    fn statements(&mut self, f: &mut Frame<'a>, block: &'a [St]) -> Result<()> {
        for (i, s) in block.iter().enumerate() {
            if self.lines > MAX_LINES {
                return Err("more instructions than fit".into());
            }
            let rest = &block[i + 1..];
            if let St::If { condition, accept, reject } = s {
                let (a, r) = (leaves(accept), leaves(reject));
                // What follows only happens on the side that does not leave.
                if !rest.is_empty() && (a == Leaves::Always) != (r == Leaves::Always) && a != Leaves::Perhaps && r != Leaves::Perhaps {
                    let c = self.part(f, *condition)?;
                    self.line(format_args!("UIF {}", c.at(0)));
                    self.block(f, accept)?;
                    if a == Leaves::Never {
                        self.block(f, rest)?;
                    }
                    self.line(format_args!("ELSE"));
                    self.block(f, reject)?;
                    if r == Leaves::Never {
                        self.block(f, rest)?;
                    }
                    self.line(format_args!("ENDIF"));
                    return Ok(());
                }
            }
            self.statement(f, s)?;
            match leaves_by(s) {
                Leaves::Always => return Ok(()),
                Leaves::Never => {}
                Leaves::Perhaps => {
                    let left = f.left.ok_or("a way out that was not expected")?;
                    self.line(format_args!("UIF {left}"));
                    if f.loops > 0 {
                        self.line(format_args!("BRK"));
                    }
                    self.line(format_args!("ELSE"));
                    self.block(f, rest)?;
                    self.line(format_args!("ENDIF"));
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn statement(&mut self, f: &mut Frame<'a>, s: &'a St) -> Result<()> {
        match s {
            St::Emit(range) => {
                for e in range.clone() {
                    let v = self.evaluate(f, e)?;
                    f.values.insert(e, v);
                }
            }
            St::Block(b) => self.statements(f, b)?,
            St::If { condition, accept, reject } => {
                let c = self.part(f, *condition)?;
                self.line(format_args!("UIF {}", c.at(0)));
                self.block(f, accept)?;
                if !reject.is_empty() {
                    self.line(format_args!("ELSE"));
                    self.block(f, reject)?;
                }
                self.line(format_args!("ENDIF"));
            }
            St::Switch { selector, cases } => self.switch(f, *selector, cases)?,
            St::Loop { body, continuing, break_if } => {
                if has_continue(body) && !(continuing.is_empty() && break_if.is_none()) {
                    return Err("`continue` in a loop that ends with something".into());
                }
                let before = self.used;
                self.line(format_args!("BGNLOOP"));
                f.loops += 1;
                self.statements(f, body)?;
                self.statements(f, continuing)?;
                if let Some(c) = break_if {
                    let c = self.part(f, *c)?;
                    self.line(format_args!("UIF {}", c.at(0)));
                    self.line(format_args!("BRK"));
                    self.line(format_args!("ENDIF"));
                }
                f.loops -= 1;
                self.line(format_args!("ENDLOOP"));
                self.used = before;
            }
            St::Break if f.loops > 0 => self.line(format_args!("BRK")),
            St::Continue if f.loops > 0 => self.line(format_args!("CONT")),
            St::Return { value } => {
                if let Some(v) = value {
                    let v = self.parts(f, *v)?;
                    let ty = f.function.result.as_ref().ok_or("a result that nobody wants")?.ty;
                    for ((to, from), (n, _)) in f.result.clone().iter().zip(v).zip(self.pieces_of(ty)?) {
                        self.op("MOV", *to, n, &[from]);
                    }
                }
                if let Some(left) = f.left {
                    let yes = self.bits(&[!0]);
                    self.op("MOV", left, 1, &[yes]);
                }
                if f.loops > 0 {
                    self.line(format_args!("BRK"));
                }
            }
            St::Kill if self.entry.stage == ShaderStage::Fragment => self.line(format_args!("KILL")),
            St::Store { pointer, value } => {
                let v = self.parts(f, *value)?;
                match self.value(f, *pointer)? {
                    Value::Pointer(p) => self.store(&p, &v)?,
                    other => return Err(format!("writing to {other:?}")),
                }
            }
            St::Call { function, arguments, result } => {
                let mut values = Vec::new();
                for a in arguments {
                    values.push(self.value(f, *a)?);
                }
                let called = &self.source.module.functions[*function];
                let r = self.call(called, &self.source.info[*function], values)?;
                if let Some(e) = result {
                    f.values.insert(*e, Value::Parts(r));
                }
            }
            other => return Err(format!("{other:?}")),
        }
        Ok(())
    }

    fn switch(&mut self, f: &mut Frame<'a>, selector: Handle<Ex>, cases: &'a [naga::SwitchCase]) -> Result<()> {
        let on = self.part(f, selector)?;
        let mut open = 0;
        let mut default = None;
        let mut asked: Option<Part> = None;
        for c in cases {
            let naga::SwitchValue::Default = c.value else {
                let v = match c.value {
                    naga::SwitchValue::I32(v) => v as u32,
                    naga::SwitchValue::U32(v) => v,
                    naga::SwitchValue::Default => continue,
                };
                let v = self.bits(&[v]);
                let mut is = self.make("USEQ", 1, &[on, v]).at(0);
                if let Some(a) = asked.take() {
                    is = self.make("OR", 1, &[is, a]).at(0);
                }
                if c.fall_through && c.body.is_empty() {
                    asked = Some(is);
                    continue;
                }
                if c.fall_through {
                    return Err("a case that goes on into the next one".into());
                }
                self.line(format_args!("UIF {is}"));
                self.block(f, case_body(&c.body)?)?;
                self.line(format_args!("ELSE"));
                open += 1;
                continue;
            };
            if c.fall_through || asked.is_some() || default.replace(&c.body).is_some() {
                return Err("a default case that goes on into the next one".into());
            }
        }
        if let Some(b) = default {
            self.block(f, case_body(b)?)?;
        }
        (0..open).for_each(|_| self.line(format_args!("ENDIF")));
        Ok(())
    }

    /// Puts a function in place and returns the registers of its result.
    fn call(&mut self, function: &'a Function, info: &'a FunctionInfo, arguments: Vec<Value>) -> Result<Vec<Part>> {
        if self.depth >= MAX_DEPTH {
            return Err("calls that are nested too deeply".into());
        }
        self.depth += 1;
        let count = function.result.as_ref().map(|r| self.pieces_of(r.ty)).transpose()?.map_or(0, |p| p.len());
        let result: Vec<Part> = (0..count).map(|_| self.new_part()).collect();
        let before = self.used;
        let mut f = Frame { function, info, values: HashMap::new(), arguments, locals: HashMap::new(), result: result.clone(), left: None, loops: 0 };
        if may_leave_early(&function.body) {
            let left = self.new_part().at(0);
            let no = self.bits(&[0]);
            self.op("MOV", left, 1, &[no]);
            f.left = Some(left);
        }
        for (h, v) in function.local_variables.iter() {
            let pieces = self.pieces_of(v.ty)?;
            let parts: Vec<Part> = pieces.iter().map(|_| self.new_part()).collect();
            let init = match v.init {
                Some(e) => self.constant(&function.expressions, e)?,
                None => pieces.iter().map(|_| self.bits(&[0])).collect(),
            };
            for ((to, from), (n, _)) in parts.iter().zip(init).zip(pieces) {
                self.op("MOV", *to, n, &[from]);
            }
            f.locals.insert(h, parts);
        }
        self.statements(&mut f, &function.body)?;
        self.used = before;
        self.depth -= 1;
        Ok(result)
    }

    // ---- The whole ----

    fn write(mut self) -> Result<Shader> {
        let stage = self.entry.stage;
        let name = match stage {
            ShaderStage::Vertex => "VERT",
            ShaderStage::Fragment => "FRAG",
            ShaderStage::Compute => "COMP",
            other => return Err(format!("a shader for {other:?}")),
        };
        let function = &self.entry.function;
        let mut arguments = Vec::new();
        for a in &function.arguments {
            let mut parts = Vec::new();
            self.inputs(a.ty, a.binding.as_ref(), &mut parts)?;
            arguments.push(Value::Parts(parts));
        }
        let result = self.call(function, self.source.info.get_entry_point(self.at), arguments)?;
        if let Some(r) = &function.result {
            let mut bindings = Vec::new();
            self.bindings(r.ty, r.binding.as_ref(), &mut bindings)?;
            for (i, ((binding, kind, n), from)) in bindings.into_iter().zip(result).enumerate() {
                let semantic = match (stage, binding) {
                    (ShaderStage::Vertex, naga::Binding::BuiltIn(BuiltIn::Position { .. })) => "POSITION".to_owned(),
                    (ShaderStage::Vertex, naga::Binding::Location { location, .. }) => format!("GENERIC[{location}]"),
                    (ShaderStage::Fragment, naga::Binding::Location { location, .. }) => format!("COLOR[{location}]"),
                    (_, other) => return Err(format!("the output {other:?}")),
                };
                let _ = writeln!(self.head, "DCL OUT[{i}], {semantic}");
                // The way to the next shader is made for floats, which could lose small integers.
                let from = match kind {
                    Kind::Float => from,
                    Kind::Uint => self.make("U2F", n, &[from]),
                    Kind::Sint => self.make("I2F", n, &[from]),
                    other => return Err(format!("an output of the kind {other:?}")),
                };
                self.line(format_args!("MOV OUT[{i}], {from}"));
            }
        }
        self.line(format_args!("END"));

        let mut text = format!("{name}\n");
        match stage {
            ShaderStage::Fragment => text += "PROPERTY FS_COORD_ORIGIN UPPER_LEFT\nPROPERTY FS_COORD_PIXEL_CENTER HALF_INTEGER\n",
            ShaderStage::Compute => {
                for (side, n) in ["WIDTH", "HEIGHT", "DEPTH"].iter().zip(self.entry.workgroup_size) {
                    let _ = writeln!(text, "PROPERTY CS_FIXED_BLOCK_{side} {n}");
                }
            }
            _ => {}
        }
        text += &self.head;
        for (slot, size) in &self.uniform_sizes {
            let _ = writeln!(text, "DCL CONST[{slot}][0..{}]", size - 1);
        }
        for i in 0..self.shader.buffers.len() {
            let _ = writeln!(text, "DCL BUFFER[{i}]");
        }
        for i in 0..self.shader.textures.len() {
            let _ = writeln!(text, "DCL SAMP[{i}]\nDCL SVIEW[{i}], 2D, FLOAT");
        }
        if self.most > 0 {
            let _ = writeln!(text, "DCL TEMP[0..{}]", self.most - 1);
        }
        for (i, [x, y, z, w]) in self.fixed.iter().enumerate() {
            let _ = writeln!(text, "IMM[{i}] UINT32 {{{x}, {y}, {z}, {w}}}");
        }
        text += &self.code;
        self.shader.text = text;
        Ok(self.shader)
    }

    /// What of a value comes from where, for its numbers and vectors.
    fn bindings(&self, ty: Handle<Type>, binding: Option<&'a naga::Binding>, out: &mut Vec<(&'a naga::Binding, Kind, usize)>) -> Result<()> {
        match (self.inner(ty), binding) {
            (TypeInner::Struct { members, .. }, _) => members.iter().try_for_each(|m| self.bindings(m.ty, m.binding.as_ref(), out)),
            (TypeInner::Scalar(s), Some(b)) => {
                out.push((b, s.kind, 1));
                Ok(())
            }
            (TypeInner::Vector { size, scalar }, Some(b)) => {
                out.push((b, scalar.kind, *size as usize));
                Ok(())
            }
            (other, _) => Err(format!("an input or output of the type {other:?}")),
        }
    }

    fn inputs(&mut self, ty: Handle<Type>, binding: Option<&'a naga::Binding>, out: &mut Vec<Part>) -> Result<()> {
        let mut all = Vec::new();
        self.bindings(ty, binding, &mut all)?;
        let fragment = self.entry.stage == ShaderStage::Fragment;
        for (b, kind, n) in all {
            let i = self.head.lines().filter(|l| l.starts_with("DCL IN[")).count() as u32;
            let s = self.head.lines().filter(|l| l.starts_with("DCL SV[")).count() as u32;
            let part = match b {
                naga::Binding::BuiltIn(BuiltIn::Position { .. }) if fragment => {
                    let _ = writeln!(self.head, "DCL IN[{i}], POSITION, LINEAR");
                    Part::new(Reg::In(i))
                }
                naga::Binding::Location { location, interpolation, .. } if fragment => {
                    let how = match interpolation {
                        Some(naga::Interpolation::Flat) => "CONSTANT",
                        Some(naga::Interpolation::Linear) => "LINEAR",
                        _ => "PERSPECTIVE",
                    };
                    let _ = writeln!(self.head, "DCL IN[{i}], GENERIC[{location}], {how}");
                    let p = Part::new(Reg::In(i));
                    match kind {
                        Kind::Float => p,
                        Kind::Uint => self.make("F2U", n, &[p]),
                        Kind::Sint => self.make("F2I", n, &[p]),
                        other => return Err(format!("an input of the kind {other:?}")),
                    }
                }
                naga::Binding::BuiltIn(b) => {
                    let name = match b {
                        BuiltIn::VertexIndex => "VERTEXID",
                        BuiltIn::InstanceIndex => "INSTANCEID",
                        BuiltIn::WorkGroupId => "BLOCK_ID",
                        BuiltIn::LocalInvocationId => "THREAD_ID",
                        other => return Err(format!("the input {other:?}")),
                    };
                    let _ = writeln!(self.head, "DCL SV[{s}], {name}");
                    let p = Part::new(Reg::System(s));
                    if *b == BuiltIn::InstanceIndex {
                        // The host counts from 0, WGSL from the first instance that is drawn.
                        self.uniform_sizes.insert(0, 1);
                        self.make("UADD", 1, &[p.at(0), Part::new(Reg::Constant(0, 0)).at(0)]).at(0)
                    } else if n == 1 {
                        p.at(0)
                    } else {
                        p
                    }
                }
                other => return Err(format!("the input {other:?}")),
            };
            out.push(part);
        }
        Ok(())
    }
}

/// Whether a function can be left where something else would still follow, so that a register has
/// to remember it.
fn may_leave_early(block: &Block) -> bool {
    let inside = |s: &St| match s {
        St::Block(b) => may_leave_early(b),
        St::If { accept, reject, .. } => may_leave_early(accept) || may_leave_early(reject),
        St::Switch { cases, .. } => cases.iter().any(|c| may_leave_early(&c.body)),
        St::Loop { body, continuing, .. } => may_leave_early(body) || may_leave_early(continuing),
        _ => false,
    };
    block.iter().any(|s| leaves_by(s) == Leaves::Perhaps || inside(s))
}

fn has_continue(block: &Block) -> bool {
    block.iter().any(|s| match s {
        St::Continue => true,
        St::Block(b) => has_continue(b),
        St::If { accept, reject, .. } => has_continue(accept) || has_continue(reject),
        St::Switch { cases, .. } => cases.iter().any(|c| has_continue(&c.body)),
        _ => false,
    })
}

fn has_break(block: &[St]) -> bool {
    block.iter().any(|s| match s {
        St::Break => true,
        St::Block(b) => has_break(b),
        St::If { accept, reject, .. } => has_break(accept) || has_break(reject),
        _ => false,
    })
}

/// A case without the `break` at its end. Others would end the loop around the switch here.
fn case_body(body: &Block) -> Result<&[St]> {
    let body: &[St] = match body.last() {
        Some(St::Break) => &body[..body.len() - 1],
        _ => body,
    };
    if has_break(body) { Err("`break` in the middle of a case".into()) } else { Ok(body) }
}
