//! What happens with files that are let go over a folder, here and on the desktop.

use alovira::Context;
use alovira::drag::{self, Effect};

use crate::names::{is_in, parent};
use crate::side::same_disk;
use crate::trash::{self, Trash};
use crate::work::Work;

/// What would happen with the dragged files in this folder, or `None` if nothing would.
pub fn effect(ctx: &Context, to: &str) -> Option<Effect> {
    let drag::Files(from) = ctx.dragged()?;
    // Which files another program has is only known when they are let go.
    if from.is_empty() {
        return Some(if ctx.input.modifiers.ctrl && to != trash::FOLDER { Effect::Copy } else { Effect::Take });
    }
    work(from.clone(), to, ctx.input.modifiers.ctrl).map(|w| if matches!(w, Work::Copy { .. }) { Effect::Copy } else { Effect::Move })
}

/// The files that are let go over a folder, and what there is to do with them: they are copied to
/// another disk and moved within one, unless Ctrl is held.
pub fn take(ctx: &mut Context, area: alovira::Rect, to: &str) -> Option<Work> {
    // Which disk a place is on is only looked up under the pointer.
    if !ctx.is_dragged_over::<drag::Files>(area) {
        return None;
    }
    let effect = effect(ctx, to)?;
    let copies = ctx.input.modifiers.ctrl;
    let drag::Files(from) = drag::take(ctx, area, effect)?;
    work(from, to, copies)
}

/// `copies` tells that Ctrl is held.
fn work(from: Vec<String>, to: &str, copies: bool) -> Option<Work> {
    // Nothing goes into itself.
    let from: Vec<String> = from.into_iter().filter(|p| !is_in(to, p)).collect();
    if to == trash::FOLDER {
        let from: Vec<String> = from.into_iter().filter(|p| !Trash::default().holds(p)).collect();
        return (!from.is_empty()).then_some(Work::Trash(from));
    }
    let copies = copies || from.iter().any(|p| !same_disk(p, to));
    if from.is_empty() || (!copies && from.iter().all(|p| parent(p) == to)) {
        return None;
    }
    let to = to.to_owned();
    Some(if copies { Work::Copy { from, to } } else { Work::Move { from, to } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(from: &[&str], to: &str, copies: bool) -> Option<(char, Vec<String>)> {
        match work(from.iter().map(|p| (*p).to_owned()).collect(), to, copies)? {
            Work::Copy { from, .. } => Some(('c', from)),
            Work::Move { from, .. } => Some(('m', from)),
            Work::Trash(from) => Some(('t', from)),
            w => panic!("{w:?}"),
        }
    }

    #[test]
    fn files_move_and_ctrl_copies() {
        let one = |c| Some((c, vec!["/home/a".to_owned()]));
        assert_eq!(of(&["/home/a"], "/home/b", false), one('m'));
        assert_eq!(of(&["/home/a"], "/home/b", true), one('c'));
        assert_eq!(of(&["/home/a"], "/home", false), None, "it is there already");
        assert_eq!(of(&["/home/a"], "/home", true), one('c'));
        assert_eq!(of(&["/home/a"], trash::FOLDER, true), one('t'));
    }

    #[test]
    fn nothing_goes_into_itself() {
        assert_eq!(of(&["/home/a"], "/home/a", true), None);
        assert_eq!(of(&["/home/a", "/home/c"], "/home/a/b", false), Some(('m', vec!["/home/c".into()])));
        assert_eq!(of(&[], "/home", true), None);
    }
}
