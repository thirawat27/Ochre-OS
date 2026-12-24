//! Files in memory: `/home` and `/usb` are volumes of their own.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{self, Error, ErrorKind, Read, Write};
use std::rc::Rc;

use backup::{Files, Info, Kind, Out};

#[derive(Clone, Debug)]
pub struct Node {
    pub info: Info,
    pub data: Vec<u8>,
    /// Reading fails after so many bytes.
    pub breaks: Option<usize>,
    /// It cannot be opened.
    pub closed: bool,
}

type Nodes = Rc<RefCell<BTreeMap<String, Node>>>;

#[derive(Default)]
pub struct Mem {
    nodes: Nodes,
    next: Cell<u64>,
    user: Cell<Option<u32>>,
    /// Bytes that still fit on `/home` and `/usb`.
    space: Rc<[Cell<Option<usize>>; 2]>,
}

pub fn at(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap()
}

fn volume(path: &str) -> u64 {
    if path.starts_with("/usb") { 1 } else { 0 }
}

impl Mem {
    pub fn user(&self, uid: u32) {
        self.user.set(Some(uid));
    }

    pub fn space(&self, on: &str, bytes: usize) {
        self.space[volume(on) as usize].set(Some(bytes));
    }

    fn put(&self, path: &str, kind: Kind, data: &[u8], time: u64) {
        self.next.set(self.next.get() + 1);
        let mode = if kind == Kind::Folder { 0o755 } else { 0o644 };
        let uid = Files::user(self);
        let info = Info { kind, size: data.len() as u64, time, mode, uid, gid: uid, id: (volume(path), self.next.get()) };
        self.nodes.borrow_mut().insert(path.into(), Node { info, data: data.into(), breaks: None, closed: false });
    }

    pub fn file(&self, path: &str, data: &[u8], time: u64) {
        self.put(path, Kind::File, data, time);
    }

    pub fn folder(&self, path: &str) {
        self.put(path, Kind::Folder, b"", 50);
    }

    pub fn link(&self, to: &str, path: &str) {
        self.put(path, Kind::Link(to.into()), b"", 60);
    }

    pub fn change(&self, path: &str, f: impl FnOnce(&mut Node)) {
        f(self.nodes.borrow_mut().get_mut(path).unwrap());
    }

    pub fn has(&self, path: &str) -> bool {
        self.nodes.borrow().contains_key(path)
    }

    pub fn data(&self, path: &str) -> Vec<u8> {
        self.nodes.borrow()[path].data.clone()
    }

    /// Everything in a folder.
    pub fn tree(&self, folder: &str) -> BTreeMap<String, Node> {
        self.nodes.borrow().iter().filter(|(p, _)| p.starts_with(&format!("{folder}/"))).map(|(p, n)| (p.clone(), n.clone())).collect()
    }

    pub fn wipe(&self, folder: &str) {
        self.nodes.borrow_mut().retain(|p, _| !p.starts_with(&format!("{folder}/")));
    }

    /// No test may reach a file through a link.
    fn parent(&self, path: &str) -> io::Result<()> {
        match self.nodes.borrow().get(at(path).0).map(|n| n.info.kind.clone()) {
            Some(Kind::Folder) => Ok(()),
            Some(Kind::Link(_)) => panic!("{path}: a link was followed"),
            _ => Err(ErrorKind::NotFound.into()),
        }
    }

    fn make(&self, path: &str, kind: Kind) -> io::Result<()> {
        self.parent(path)?;
        if self.has(path) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        self.put(path, kind, b"", 1000);
        Ok(())
    }

    fn set(&self, path: &str, f: impl FnOnce(&mut Info)) -> io::Result<()> {
        let mut nodes = self.nodes.borrow_mut();
        let n = nodes.get_mut(path).ok_or(ErrorKind::NotFound)?;
        f(&mut n.info);
        Ok(())
    }
}

struct In(Node, usize);

impl Read for In {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let end = self.0.breaks.unwrap_or(self.0.data.len());
        if self.0.breaks == Some(self.1) {
            return Err(Error::other("the disk is broken"));
        }
        let n = to.len().min(end - self.1).min(5000);
        to[..n].copy_from_slice(&self.0.data[self.1..self.1 + n]);
        self.1 += n;
        Ok(n)
    }
}

struct New(Nodes, String, Rc<[Cell<Option<usize>>; 2]>);

impl Write for New {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let space = &self.2[volume(&self.1) as usize];
        let left = space.get().unwrap_or(usize::MAX);
        if left == 0 && !data.is_empty() {
            return Err(ErrorKind::StorageFull.into());
        }
        let n = data.len().min(left);
        space.set(Some(left - n));
        let mut nodes = self.0.borrow_mut();
        let node = nodes.get_mut(&self.1).unwrap();
        node.data.extend(&data[..n]);
        node.info.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Out for New {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Files for Mem {
    fn info(&self, path: &str) -> io::Result<Info> {
        Ok(self.nodes.borrow().get(path).ok_or(ErrorKind::NotFound)?.info.clone())
    }

    fn names(&self, folder: &str) -> io::Result<Vec<String>> {
        Ok(self.nodes.borrow().keys().filter(|p| at(p).0 == folder).map(|p| at(p).1.to_owned()).collect())
    }

    fn volume(&self, folder: &str) -> io::Result<u64> {
        Ok(self.info(folder)?.id.0)
    }

    fn open(&self, path: &str) -> io::Result<(Box<dyn Read>, Info)> {
        self.parent(path)?;
        let n = self.nodes.borrow().get(path).ok_or(ErrorKind::NotFound)?.clone();
        assert_eq!(n.info.kind, Kind::File);
        if n.closed { Err(ErrorKind::PermissionDenied.into()) } else { Ok((Box::new(In(n.clone(), 0)), n.info)) }
    }

    fn create(&self, path: &str) -> io::Result<Box<dyn Out>> {
        self.make(path, Kind::File)?;
        Ok(Box::new(New(self.nodes.clone(), path.into(), self.space.clone())))
    }

    fn create_folder(&self, path: &str) -> io::Result<()> {
        self.make(path, Kind::Folder)
    }

    fn create_link(&self, to: &str, path: &str) -> io::Result<()> {
        self.make(path, Kind::Link(to.into()))
    }

    fn remove(&self, path: &str) -> io::Result<()> {
        if !self.tree(path).is_empty() {
            return Err(ErrorKind::DirectoryNotEmpty.into());
        }
        self.nodes.borrow_mut().remove(path).map(drop).ok_or(ErrorKind::NotFound.into())
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        self.parent(to)?;
        let node = self.nodes.borrow_mut().remove(from).ok_or(ErrorKind::NotFound)?;
        self.nodes.borrow_mut().insert(to.into(), node);
        Ok(())
    }

    fn sync(&self, path: &str) -> io::Result<()> {
        self.info(path).map(drop)
    }

    fn set_owner(&self, path: &str, uid: u32, gid: u32) -> io::Result<()> {
        assert_eq!(Files::user(self), 0);
        self.set(path, |i| (i.uid, i.gid) = (uid, gid))
    }

    fn set_mode(&self, path: &str, mode: u16) -> io::Result<()> {
        self.set(path, |i| i.mode = mode)
    }

    fn set_time(&self, path: &str, time: u64) -> io::Result<()> {
        self.set(path, |i| i.time = time)
    }

    fn user(&self) -> u32 {
        self.user.get().unwrap_or(1000)
    }

    fn now(&self) -> u64 {
        1_800_000_000
    }
}
