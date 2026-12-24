//! `wasm`: runs WebAssembly programs, made for any system by a compiler for `wasm32-wasip1`, or
//! single functions of a module.
//!
//! The program runs in `wasmi`, which interprets it. What it can ask of the system is in [`wasi`]:
//! its arguments, the terminal, the clock and the folders that were named with `-d`. The process
//! puts itself in a sandbox with just those folders too, so a mistake here does not open more.

mod wasi;

use std::path::Path;
use wasmi::{Engine, Linker, Module, Store, Val, ValType};

const HELP: &str = "usage: wasm [-d folder]… [-e NAME=value]… [-f function] file [argument…]
Runs a WebAssembly program (.wasm, or .wat as text).
  -d the program may use this folder   -e it gets this variable
  -f calls one function of the file with numbers, and shows what it returns";

#[derive(Default, Debug, PartialEq)]
struct Options {
    folders: Vec<String>,
    env: Vec<String>,
    function: Option<String>,
    /// The file and its arguments.
    program: Vec<String>,
}

fn options(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("option {a} needs a value"));
        match a.as_str() {
            "-d" => o.folders.push(value()?),
            "-e" => o.env.push(value()?),
            "-f" => o.function = Some(value()?),
            _ if a.starts_with('-') && a.len() > 1 => return Err(format!("unknown option {a}")),
            _ => {
                o.program.push(a);
                o.program.extend(args);
                break;
            }
        }
    }
    if o.program.is_empty() { Err("which file? Try wasm --help".into()) } else { Ok(o) }
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--help") {
        println!("{HELP}");
        return;
    }
    let code = options(args).and_then(|o| start(&o)).unwrap_or_else(|e| {
        eprintln!("wasm: {e}");
        1
    });
    std::process::exit(code);
}

fn start(o: &Options) -> Result<i32, String> {
    let file = &o.program[0];
    let code = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    // Until the end: this process runs nothing else.
    let _acts = rt::permission::act_for(file, &code, false).map_err(|e| format!("{file}: {}", rt::abi::err::name(e)))?;
    let mut state = wasi::State::new(o.program.clone(), o.env.clone());
    let mut rules = String::new();
    for f in &o.folders {
        let real = std::fs::canonicalize(f).map_err(|e| format!("{f}: {e}"))?;
        rules += &format!("w {}\n", real.display());
        state.open_folder(f, &real);
    }
    rt::proc::sandbox(&rules, 0).map_err(|e| format!("no sandbox: {}", rt::abi::err::name(e)))?;
    run(&code, state, o.function.as_deref()).map_err(|e| format!("{}: {e}", Path::new(file).display()))
}

/// The exit code of a program, or of what `function` returned: 0.
fn run(code: &[u8], state: wasi::State, function: Option<&str>) -> Result<i32, wasmi::Error> {
    let engine = Engine::default();
    let module = Module::new(&engine, code)?;
    let mut store = Store::new(&engine, state);
    let mut linker = Linker::new(&engine);
    wasi::link(&mut linker)?;
    let ended = linker.instantiate_and_start(&mut store, &module).and_then(|instance| {
        let Some(name) = function else {
            return instance.get_typed_func::<(), ()>(&store, "_start")?.call(&mut store, ());
        };
        // What a library has to do before anything else.
        if let Ok(first) = instance.get_typed_func::<(), ()>(&store, "_initialize") {
            first.call(&mut store, ())?;
        }
        let f = instance.get_func(&store, name).ok_or_else(|| wasmi::Error::new(format!("there is no function {name}")))?;
        let ty = f.ty(&store);
        let given = store.data().args()[1..].to_vec();
        if given.len() != ty.params().len() {
            return Err(wasmi::Error::new(format!("{name} takes {} numbers", ty.params().len())));
        }
        let given: Vec<Val> = given.iter().zip(ty.params()).map(|(text, ty)| number(text, *ty)).collect::<Result<_, _>>()?;
        let mut results = vec![Val::I32(0); ty.results().len()];
        f.call(&mut store, &given, &mut results)?;
        results.iter().for_each(|r| println!("{}", shown(r)));
        Ok(())
    });
    match ended {
        Ok(()) => Ok(0),
        Err(e) => e.i32_exit_status().ok_or(e),
    }
}

fn number(text: &str, ty: ValType) -> Result<Val, wasmi::Error> {
    let value = match ty {
        ValType::I32 => text.parse().map(Val::I32).ok().or_else(|| text.parse::<u32>().ok().map(|n| Val::I32(n as i32))),
        ValType::I64 => text.parse().map(Val::I64).ok().or_else(|| text.parse::<u64>().ok().map(|n| Val::I64(n as i64))),
        ValType::F32 => text.parse::<f32>().ok().map(|n| Val::F32(n.into())),
        ValType::F64 => text.parse::<f64>().ok().map(|n| Val::F64(n.into())),
        _ => None,
    };
    value.ok_or_else(|| wasmi::Error::new(format!("'{text}' does not fit here")))
}

fn shown(v: &Val) -> String {
    match v {
        Val::I32(n) => n.to_string(),
        Val::I64(n) => n.to_string(),
        Val::F32(n) => f32::from(*n).to_string(),
        Val::F64(n) => f64::from(*n).to_string(),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests;
