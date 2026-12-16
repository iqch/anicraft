# Native NURBS Regions — AC-R234

A Region is a single live Native NURBS object composed of two closed contours. Craft NURBS R10 supplies the distance field and antialiased rasterization; no additional geometry library is required.

## Authoring

On the active unlocked artwork layer, create two ordinary closed Native NURBS curves. Select outer first, then Shift-select inner. Click **Create NURBS Region** in Native NURBS Properties. The command captures the current evaluated contours, rebases the inner into the outer object's coordinates, and replaces those objects at the current key. Other explicitly authored keys remain intact. Double-click the resulting object with Selection to enter Native NURBS Edit; the blue and yellow outlines identify the outer and inner curves. Both curves retain their control points and weights. Drag the handles or a contour; use the Curve drop-down to choose its properties. Swap contours explicitly if selected in the wrong order. A Region must keep both contours closed.

## Material and falloff

The Region has independent Solid RGBA, Linear/Radial Gradient (including stop alpha), or a Library Bitmap fill, plus Fill opacity and ordinary object opacity. A bitmap is mapped across the outer bounds; it is not a rasterized Region mask. The blend spline describes the field between the boundaries: (0,1) at the inner contour and (1,0) at the outer contour, with shape-preserving interpolation. Inside the inner contour the field is one, and outside the outer contour it is zero. Final alpha also includes material and object opacity. The profile endpoints are fixed, and intermediate points are editable using the standard profile editor.

Regions are evaluated using the native renderer's output tiles and preview scale, with own and inherited transform enlargement included. The renderer has its existing maximum scale of 8 and pixel/geometry budgets. Arbitrarily high-resolution exports beyond the native export path's usual pixel density are not validated. There is no fixed-size mask stored in the document. The bitmap texture itself has finite source resolution.

## Animation

Region appearance keys belong to the existing Timeline. Compatible fill colors, gradient stops/geometry, fill opacity and equal-count blend profiles interpolate between authored values; endpoints of the profile remain fixed. Different fill types, bitmap IDs, or incompatible profiles switch at the key. Normal native object transforms and CV positions/weights use the existing NativeTracks. Compatible Region geometry snapshots also interpolate coordinates and weights, and compatible contour transforms interpolate coefficients. No independent Dope Sheet is introduced. The explicit material keys require document format v15. Older Regions without independent material retain the default falloff and root paint fallback.

## Break Apart and resources

Break Apart captures the current evaluated Region as an ordinary bitmap-filled shape and restores two individual NURBS contours with their authored appearances. The three objects exist on the current key. Other authored keys retain their native objects. Bake Native NURBS to Bitmap remains non-destructive. Bitmap baking uses native-local 1x pixels, preserves placement, and observes the existing 8192-edge/16 MP limit. Direct native clipboard transfer carries referenced bitmaps; Library use counting and deletion account for these references.

First iteration limitations: creation and Break Apart require the same active, unlocked and visible layer, simple standalone contours without Debris, bone anchors, routing or instance overrides. Direct symbol-owned (rather than layer-owned) conversion, inherited/referenced artwork, and cross-document symbol transfers are not validated. Nesting/self-intersection is not strictly constrained; the outer contour clips the field. Bitmap placement is fitted to outer bounds, not an independently animated bitmap matrix. Compatible blend profiles interpolate linearly in time; no separate easing editor for material keys yet. Fully invisible objects cannot be baked using the existing bitmap bake contract.

Commands: `native.create_region {outer,inner}`, `native.region_style {native,frame,paint?,bitmap?,opacity?,points?}`, `native.region_swap {native}`, `native.break_apart {native}`. Standard native control and transform commands remain applicable.

## Acceptance

Create nested closed contours, double-click and edit both, switch fill types, change the falloff and opacity at two compatible keys, scrub and save/reopen. Check enlarged Stage preview, output image, Undo/Redo, direct clipboard transfer and Break Apart placement with both restored contours. Rust regression cases are included for material interpolation, topology restriction, bitmap alpha, preview resolution, conversion and Undo; they have not been run in this environment. Cargo/Windows GUI acceptance remains pending.
