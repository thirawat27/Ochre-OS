//! `pkg`: the App Store on the command line.
//!
//! ```text
//! pkg list                 packages the sources offer (and which are installed)
//! pkg installed            installed packages
//! pkg info NAME            details of a package
//! pkg search WORDS         packages whose name, title or summary match
//! pkg install NAME|FILE    install an app by name, or from a local .oapp or .opk file
//! pkg remove NAME          remove an installed package
//! pkg upgrade              install every newer version the sources offer
//! pkg sources              list sources; pkg source add|remove URL
//! ```

use crate::ops;

fn usage() -> i32 {
    println!(
        "usage: pkg list | installed | info NAME | search WORDS | install NAME|FILE [--downgrade] | remove NAME | upgrade | sources | source add|remove URL|registry"
    );
    2
}

fn fail(msg: &str) -> i32 {
    println!("pkg: {msg}");
    ops::log(&format!("refused: {msg}"));
    1
}

fn report_errors(cat: &ops::Catalog) {
    for (s, e) in &cat.errors {
        println!("pkg: source {s} not used: {e}");
    }
}

pub fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let args = rt::args();
    let arg = |i: usize| args.get(i).map(|s| s.as_str());
    match arg(0) {
        Some("list") => {
            let cat = ops::catalog();
            report_errors(&cat);
            let inst = ops::installed();
            for a in &cat.items {
                let m = &a.manifest;
                let mark = match inst.iter().find(|i| i.manifest.name == m.name) {
                    Some(i) if i.manifest.version < m.version => format!(" [installed {}, update]", i.manifest.version),
                    Some(_) => String::from(" [installed]"),
                    None => String::new(),
                };
                println!("{} {} - {}{}", m.name, m.version, m.title, mark);
            }
            ops::log(&format!("{} packages available from {} sources", cat.items.len(), ops::sources().len()));
            0
        }
        Some("installed") => {
            let inst = ops::installed();
            for i in &inst {
                println!("{} {} ({})", i.manifest.name, i.manifest.version, i.source);
            }
            ops::log(&format!("{} packages installed", inst.len()));
            0
        }
        Some("info") => {
            let Some(name) = arg(1) else { return usage() };
            let cat = ops::catalog();
            let Some(a) = cat.find(name) else { return fail(&format!("no package called {name}")) };
            let m = &a.manifest;
            println!(
                "{} {}\n{}\n{}\ncategory: {}\nsize: {}\nlicence: {}\nsource: {} ({})",
                m.name,
                m.version,
                m.title,
                m.summary,
                m.category,
                alovira::files::size(a.size),
                a.license,
                a.origin,
                a.source
            );
            0
        }
        Some("search") => {
            let words: Vec<String> = args[1..].iter().map(|w| w.to_lowercase()).collect();
            if words.is_empty() || words.iter().any(|w| w.len() > 64) {
                return fail("nothing to search for");
            }
            let cat = ops::catalog();
            let mut n = 0;
            for a in &cat.items {
                let m = &a.manifest;
                let hay = format!("{} {} {} {}", m.name, m.title, m.summary, m.title_th.as_deref().unwrap_or("")).to_lowercase();
                if words.iter().all(|w| hay.contains(w.as_str())) {
                    println!("{} {} - {}", m.name, m.version, m.title);
                    n += 1;
                }
            }
            ops::log(&format!("search found {n} packages"));
            0
        }
        Some("install") => {
            let Some(what) = arg(1) else { return usage() };
            let downgrade = args.iter().any(|a| a == "--downgrade");
            let r = if what.ends_with(".opk") || what.ends_with(".oapp") || what.contains('/') {
                ops::install_file(what)
            } else {
                if let Err(e) = pkg::check_name(what) {
                    return fail(&e.to_string());
                }
                let cat = ops::catalog();
                report_errors(&cat);
                match cat.find(what) {
                    Some(a) => ops::install(a, downgrade, &mut |_| ()),
                    None => Err(format!("no source offers {what}")),
                }
            };
            match r {
                Ok(m) => {
                    println!("pkg: {m}");
                    0
                }
                Err(e) => fail(&e),
            }
        }
        Some("remove") => {
            let Some(name) = arg(1) else { return usage() };
            match ops::remove(name) {
                Ok(m) => {
                    println!("pkg: {m}");
                    0
                }
                Err(e) => fail(&e),
            }
        }
        Some("upgrade") => {
            let cat = ops::catalog();
            report_errors(&cat);
            let inst = ops::installed();
            let ups = ops::upgrades(&cat, &inst);
            let mut failed = 0;
            for a in &ups {
                match ops::install(a, false, &mut |_| ()) {
                    Ok(m) => println!("pkg: {m}"),
                    Err(e) => {
                        failed += 1;
                        fail(&e);
                    }
                }
            }
            ops::log(&format!("upgrade: {} upgraded, {failed} failed", ups.len() - failed));
            if failed > 0 { 1 } else { 0 }
        }
        Some("sources") => {
            for s in ops::sources() {
                println!("{s}");
            }
            0
        }
        Some("source") => {
            let (Some(op), Some(url)) = (arg(1), arg(2)) else { return usage() };
            let r = match op {
                "add" => ops::add_source(url),
                "remove" => ops::remove_source(url),
                _ => return usage(),
            };
            match r {
                Ok(()) => {
                    ops::log(&format!("source {op} {url}"));
                    println!("pkg: source {op} {url}");
                    0
                }
                Err(e) => fail(&e),
            }
        }
        _ => usage(),
    }
}
