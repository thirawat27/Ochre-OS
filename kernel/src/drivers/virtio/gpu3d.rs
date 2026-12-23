//! 3D on a virtio-gpu that offers it (`VIRTIO_GPU_F_VIRGL`).
//!
//! A program opens a context (`GPU_OPEN`), makes resources in it (textures and buffers) and sends
//! streams of virgl commands, which the host checks and carries out on its graphics card. Memory
//! behind a resource is a shared memory object of the program, so what the card has drawn arrives
//! there without another copy.
//!
//! The host knows resources by numbers that count for the whole device, but a context can only
//! use those that were attached to it, and only its own are.

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::{GpuCopy, GpuResource, err, sys};

use super::DmaBuf;
use super::gpu::{GPU, HDR, RESP_OK_NODATA, VirtioGpu, hdr};
use crate::mm::{PAGE_SIZE, user};
use crate::proc::{self, FdObj};
use crate::shm::ShmObj;
use crate::sync::SpinLock;

const CMD_GET_CAPSET_INFO: u32 = 0x0108;
const CMD_GET_CAPSET: u32 = 0x0109;
const CMD_CTX_CREATE: u32 = 0x0200;
const CMD_CTX_DESTROY: u32 = 0x0201;
const CMD_CTX_ATTACH_RESOURCE: u32 = 0x0202;
pub(super) const CMD_RESOURCE_CREATE_3D: u32 = 0x0204;
const CMD_TRANSFER_TO_HOST_3D: u32 = 0x0205;
const CMD_TRANSFER_FROM_HOST_3D: u32 = 0x0206;
const CMD_SUBMIT_3D: u32 = 0x0207;
const RESP_OK_CAPSET_INFO: u32 = 0x1102;
const RESP_OK_CAPSET: u32 = 0x1103;

/// The capabilities of virgl, second edition.
const CAPSET_VIRGL2: u32 = 2;
const MAX_CAPS: usize = 8192;

const MAX_CONTEXTS: usize = 64;
const MAX_RESOURCES: usize = 4096;
/// Bytes that the resources of one context may take on the host.
const MAX_BYTES: u64 = 1 << 30;
/// Largest stream of commands, and the pieces it is sent in.
const MAX_STREAM: usize = 2 << 20;
const PIECE: usize = 64 << 10;

struct Resource {
    id: u32,
    bytes: u64,
    /// The device writes there, so it has to outlive the resource.
    memory: Option<Arc<ShmObj>>,
    desc: GpuResource,
}

#[derive(Default)]
struct State {
    resources: Vec<Resource>,
    bytes: u64,
}

/// What a descriptor from `GPU_OPEN` stands for.
pub struct Context {
    id: u32,
    state: SpinLock<State>,
}

/// Contexts that were closed. Closing can happen where nothing may sleep, so the next call that
/// uses the device takes them down.
static CLOSED: SpinLock<Vec<(u32, State)>> = SpinLock::named("gpu-closed", Vec::new());
/// Numbers of the contexts in use.
static USED: SpinLock<Vec<u32>> = SpinLock::named("gpu-contexts", Vec::new());

impl Drop for Context {
    fn drop(&mut self) {
        CLOSED.lock().push((self.id, core::mem::take(&mut *self.state.lock())));
    }
}

fn ctx_hdr(ty: u32, ctx: u32) -> [u32; 6] {
    let mut h = hdr(ty);
    h[4] = ctx;
    h
}

fn command<const N: usize>(ty: u32, ctx: u32, rest: &[u32]) -> [u32; N] {
    let mut c = [0; N];
    c[..6].copy_from_slice(&ctx_hdr(ty, ctx));
    c[6..6 + rest.len()].copy_from_slice(rest);
    c
}

impl VirtioGpu {
    /// The capabilities of the 3D part, empty if it has none that we know.
    pub(super) fn read_caps(&mut self) -> Vec<u32> {
        for i in 0..self.capsets().min(8) {
            let Some(r) = self.exec(&command::<8>(CMD_GET_CAPSET_INFO, 0, &[i]), &[], HDR + 16) else { break };
            let (id, version, size) = (r[6], r[7], r[8] as usize);
            if r[0] != RESP_OK_CAPSET_INFO || id != CAPSET_VIRGL2 || size == 0 || size > MAX_CAPS {
                continue;
            }
            let Some(r) = self.exec(&command::<8>(CMD_GET_CAPSET, 0, &[id, version]), &[], HDR + size.next_multiple_of(4)) else { break };
            if r[0] == RESP_OK_CAPSET {
                return r[6..].to_vec();
            }
        }
        Vec::new()
    }

    fn drop_resource(&mut self, r: Resource) {
        if r.memory.is_some() {
            self.exec_ok(&command::<8>(super::gpu::CMD_RESOURCE_DETACH_BACKING, 0, &[r.id]), &[]);
        }
        self.exec_ok(&command::<8>(super::gpu::CMD_RESOURCE_UNREF, 0, &[r.id]), &[]);
        if self.is_broken() {
            // The device may still write there.
            core::mem::forget(r.memory);
        }
    }

    /// Takes down what was closed since the last call.
    fn bury(&mut self) {
        let closed = core::mem::take(&mut *CLOSED.lock());
        for (id, state) in closed {
            self.exec_ok(&ctx_hdr(CMD_CTX_DESTROY, id), &[]);
            for r in state.resources {
                self.drop_resource(r);
            }
            USED.lock().retain(|&u| u != id);
        }
    }

    fn submit_stream(&mut self, ctx: u32, pieces: &[DmaBuf], len: usize) -> Result<(), isize> {
        let head = DmaBuf::new(64 + HDR).ok_or(-err::ENOMEM)?;
        for (i, w) in command::<8>(CMD_SUBMIT_3D, ctx, &[len as u32]).into_iter().enumerate() {
            unsafe { head.ptr::<u32>(i * 4).write_volatile(w) };
        }
        let mut chain = alloc::vec![(head.pa, 32, false)];
        chain.extend(pieces.iter().enumerate().map(|(i, p)| (p.pa, (len - i * PIECE).min(PIECE), false)));
        chain.push((head.pa + 64, HDR, true));
        if !self.run_chain(&chain) {
            if self.is_broken() {
                // The device may still use it.
                core::mem::forget(head);
            }
            return Err(-err::EIO);
        }
        let answer = unsafe { head.ptr::<u32>(64).read_volatile() };
        if answer == RESP_OK_NODATA { Ok(()) } else { Err(-err::EIO) }
    }
}

/// Bytes a resource takes at most: 8 for a pixel of the largest format, and a third for its
/// smaller copies.
fn bytes_of(r: &GpuResource) -> u64 {
    let of_buffer = r.target == 0;
    let all = r.width as u64 * r.height as u64 * r.depth as u64 * r.array_size as u64;
    if of_buffer { all } else { all * 8 * if r.last_level > 0 { 4 } else { 3 } / 3 }
}

fn is_sane(r: &GpuResource) -> bool {
    let side = 1..=16384;
    let buffer = r.target == 0 && r.height == 1 && r.depth == 1 && r.array_size == 1 && r.last_level == 0 && (1..=256 << 20).contains(&r.width);
    let texture = r.target == 2 && side.contains(&r.width) && side.contains(&r.height) && r.depth == 1 && r.array_size == 1 && r.last_level < 15;
    (buffer || texture) && r.samples == 0
}

/// Runs `f` with the device, after what was closed is gone.
fn with_gpu<R>(f: impl FnOnce(&mut VirtioGpu) -> Result<R, isize>) -> Result<R, isize> {
    let mut g = GPU.lock();
    let g = g.as_mut().ok_or(-err::ENODEV)?;
    if g.is_broken() {
        return Err(-err::EIO);
    }
    g.bury();
    f(g)
}

/// Takes down what was closed, for when no other call may follow: it holds memory here and on the
/// host. Sleeps.
pub fn tidy() {
    if !CLOSED.lock().is_empty() {
        let _ = with_gpu(|_| Ok(()));
    }
}

pub fn syscall(n: usize, a: [usize; 6]) -> Result<isize, isize> {
    if n == sys::GPU_OPEN {
        return open(a[0], a[1]);
    }
    let p = proc::current_process().ok_or(-err::ESRCH)?;
    let FdObj::Gpu(ctx) = p.get_fd(a[0])? else { return Err(-err::EBADF) };
    match n {
        sys::GPU_CREATE => {
            let desc: GpuResource = user::read_val(a[1])?;
            let memory = match a[2] {
                usize::MAX => None,
                fd => match p.get_fd(fd)? {
                    FdObj::Shm(o) => Some(o),
                    _ => return Err(-err::EBADF),
                },
            };
            create(&ctx, desc, memory)
        }
        // Only taken out with a device that answers: a broken one may still write to its memory.
        sys::GPU_FREE => with_gpu(|g| {
            let gone = {
                let mut s = ctx.state.lock();
                let i = s.resources.iter().position(|r| r.id as usize == a[1]).ok_or(-err::EINVAL)?;
                let r = s.resources.swap_remove(i);
                s.bytes -= r.bytes;
                r
            };
            g.drop_resource(gone);
            Ok(0)
        }),
        sys::GPU_SUBMIT => submit(&ctx, a[1], a[2]),
        sys::GPU_COPY => copy(&ctx, user::read_val(a[1])?),
        _ => Err(-err::ENOSYS),
    }
}

/// `GPU_OPEN(caps, len)`: writes as much of the capabilities as fits and returns a descriptor.
fn open(caps: usize, len: usize) -> Result<isize, isize> {
    let p = proc::current_process().ok_or(-err::ESRCH)?;
    let (ctx, words) = with_gpu(|g| {
        if g.caps.is_empty() {
            return Err(-err::ENODEV);
        }
        let id = {
            let mut used = USED.lock();
            let id = (1..=MAX_CONTEXTS as u32).find(|i| !used.contains(i)).ok_or(-err::EBUSY)?;
            used.push(id);
            id
        };
        // From here on dropping it gives the number back.
        let ctx = Arc::new(Context { id, state: SpinLock::named("gpu-context", State::default()) });
        let mut c = [0u32; 24];
        c[..6].copy_from_slice(&ctx_hdr(CMD_CTX_CREATE, id));
        if !g.exec_ok(&c, &[]) {
            return Err(-err::EIO);
        }
        Ok((ctx, g.caps.clone()))
    })?;
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    user::copy_to_user(caps, &bytes[..len.min(bytes.len())])?;
    p.alloc_fd(FdObj::Gpu(ctx)).map(|fd| fd as isize)
}

/// `GPU_CREATE(fd, &GpuResource, shm or usize::MAX)`: a new resource; returns its number.
fn create(ctx: &Context, desc: GpuResource, memory: Option<Arc<ShmObj>>) -> Result<isize, isize> {
    if !is_sane(&desc) {
        return Err(-err::EINVAL);
    }
    let bytes = bytes_of(&desc);
    with_gpu(|g| {
        // With the device locked, so that two threads cannot pass this together.
        {
            let s = ctx.state.lock();
            if s.resources.len() >= MAX_RESOURCES || s.bytes + bytes > MAX_BYTES {
                return Err(-err::ENOMEM);
            }
        }
        let id = g.new_id();
        let d = &desc;
        let words = [id, d.target, d.format, d.bind, d.width, d.height, d.depth, d.array_size, d.last_level, d.samples, d.flags, 0];
        if !g.exec_ok(&command::<18>(CMD_RESOURCE_CREATE_3D, 0, &words), &[]) {
            return Err(-err::EINVAL);
        }
        let mut r = Resource { id, bytes, memory: None, desc };
        let attached = memory.is_none_or(|m| {
            let done = g.attach_frames(id, m.frames());
            r.memory = Some(m);
            done
        });
        if !attached || !g.exec_ok(&command::<8>(CMD_CTX_ATTACH_RESOURCE, ctx.id, &[id]), &[]) {
            g.drop_resource(r);
            return Err(-err::EIO);
        }
        let mut s = ctx.state.lock();
        s.bytes += bytes;
        s.resources.push(r);
        Ok(id as isize)
    })
}

/// `GPU_SUBMIT(fd, commands, bytes)`: has the host carry out a stream of commands.
fn submit(ctx: &Context, from: usize, len: usize) -> Result<isize, isize> {
    if len == 0 || len > MAX_STREAM || !len.is_multiple_of(4) {
        return Err(-err::EINVAL);
    }
    let mut pieces = Vec::new();
    for at in (0..len).step_by(PIECE) {
        let n = (len - at).min(PIECE);
        let piece = DmaBuf::new(n.next_multiple_of(PAGE_SIZE)).ok_or(-err::ENOMEM)?;
        user::copy_from_user(from + at, &mut piece.as_mut_slice()[..n])?;
        pieces.push(piece);
    }
    with_gpu(|g| {
        let r = g.submit_stream(ctx.id, &pieces, len);
        if g.is_broken() {
            core::mem::forget(pieces);
        }
        r.map(|_| 0)
    })
}

/// `GPU_COPY(fd, &GpuCopy)`: copies between a resource and the memory behind it, and waits.
fn copy(ctx: &Context, c: GpuCopy) -> Result<isize, isize> {
    {
        let s = ctx.state.lock();
        let r = s.resources.iter().find(|r| r.id == c.resource).ok_or(-err::EINVAL)?;
        let size = r.memory.as_ref().ok_or(-err::EINVAL)?.len() as u64;
        let (w, h) = ((r.desc.width >> c.level.min(31)).max(1), (r.desc.height >> c.level.min(31)).max(1));
        let inside = |at: u32, len: u32, all: u32| len > 0 && at.checked_add(len).is_some_and(|end| end <= all);
        let rows = c.h.saturating_sub(1) as u64;
        // The host checks this too, against the size of the memory.
        let end = c.offset.checked_add(c.stride as u64 * rows).and_then(|v| v.checked_add(c.w as u64));
        if c.level > r.desc.last_level || !inside(c.x, c.w, w) || !inside(c.y, c.h, h) || end.is_none_or(|e| e > size) {
            return Err(-err::EINVAL);
        }
    }
    let ty = if c.to_card != 0 { CMD_TRANSFER_TO_HOST_3D } else { CMD_TRANSFER_FROM_HOST_3D };
    let words = [c.x, c.y, 0, c.w, c.h, 1, c.offset as u32, (c.offset >> 32) as u32, c.resource, c.level, c.stride, 0];
    super::dma_barrier();
    with_gpu(|g| if g.exec_ok(&command::<18>(ty, ctx.id, &words), &[]) { Ok(0) } else { Err(-err::EIO) })
}
