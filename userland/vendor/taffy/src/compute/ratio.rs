//! Ochre: the height of a flex or grid container that has an `aspect-ratio`.
use crate::MaybeMath;
use crate::geometry::Size;
use crate::style::{CalcHandle, CoreStyle, Overflow};
use crate::tree::{LayoutInput, LayoutOutput, LayoutPartialTree, NodeId, RequestedAxis, RunMode, SizingMode};
use crate::util::MaybeResolve;
use crate::util::ResolveOrZero;

/// What of the style of a container its height by its ratio needs.
pub(crate) struct ByRatio {
    /// The height that follows from the width, within the limits of the style.
    height: f32,
    /// Whether what is in the container makes it higher (`min-height: auto`).
    grows: bool,
}

/// The height by the ratio, if the parent gave the width and nothing else tells the height. While the
/// parent looks for sizes that fit what is inside, it gives no width, and none is made up here.
pub(crate) fn by_ratio(
    style: &impl CoreStyle,
    inputs: &LayoutInput,
    calc: impl Fn(CalcHandle, f32) -> f32 + Copy,
) -> Option<ByRatio> {
    let ratio = style.aspect_ratio().filter(|r| r.is_finite() && *r > 0.0)?;
    let width = inputs.known_dimensions.width?;
    if inputs.known_dimensions.height.is_some()
        || inputs.run_mode == RunMode::PerformHiddenLayout
        || (inputs.sizing_mode == SizingMode::InherentSize && style.size().maybe_resolve(inputs.parent_size, calc).height.is_some())
    {
        return None;
    }
    let edges = (style.padding().resolve_or_zero(inputs.parent_size.width, calc)
        + style.border().resolve_or_zero(inputs.parent_size.width, calc))
    .sum_axes();
    let content = style.box_sizing() == crate::style::BoxSizing::ContentBox;
    let more = if content { edges } else { Size::ZERO };
    let limit = |s: Size<Option<f32>>| s.maybe_add(more).height;
    let min = limit(style.min_size().maybe_resolve(inputs.parent_size, calc));
    let max = limit(style.max_size().maybe_resolve(inputs.parent_size, calc));
    Some(ByRatio {
        height: ((width - more.width) / ratio + more.height).maybe_clamp(min, max).max(edges.height),
        grows: min.is_none() && max.is_none() && !matches!(style.overflow().y, Overflow::Scroll | Overflow::Hidden),
    })
}

/// Lays a container out with that height.
pub(crate) fn with_ratio<T: LayoutPartialTree>(
    tree: &mut T,
    node: NodeId,
    inputs: LayoutInput,
    found: Option<ByRatio>,
    layout: fn(&mut T, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let Some(ByRatio { mut height, grows }) = found else { return layout(tree, node, inputs) };
    if grows {
        let ask = LayoutInput { run_mode: RunMode::ComputeSize, axis: RequestedAxis::Both, ..inputs };
        height = height.max(layout(tree, node, ask).size.height);
    }
    let known_dimensions = Size { height: Some(height), ..inputs.known_dimensions };
    let known_dimensions_are_definite = Size { height: true, ..inputs.known_dimensions_are_definite };
    layout(tree, node, LayoutInput { known_dimensions, known_dimensions_are_definite, ..inputs })
}
