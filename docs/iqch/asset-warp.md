# Asset Warp — mesh topology, deformation and LayerRig (R383–R389)

## Artist workflow

Select a supported vector shape or bitmap and use Asset Warp to place pins. Mesh controls density. Algorithm selects **Classic** (existing rigid MLS, default) or **ARAP** (local triangle rotations and global mesh reconciliation). Topology selects **Grid** (default) or **Alpha**. Alpha is intended for rectangular bitmap artwork without cropping, repetition or stroke; it extracts alpha contours, simplifies them while retaining corners and uses constrained Delaunay-style triangulation adapted from PhotoCraft. Interior triangles can be coarser than silhouette edges. Rebuild after replacing the bitmap; changing density rebuilds topology while retaining pins. The mesh is stored in the document, not triangulated on every drag.

Algorithm and topology changes apply to linked mesh keys without authoring a new deformation key. ARAP reuses matrix factorization where possible; numerical failure falls back to Classic. Conflicting constraints may yield approximate results.

## Binding and pin editing

On a LayerRig artwork layer, place pins preferably in T-pose. Binding has independent **Pins** (default on) and **Contour points** (default off) switches. Contour points provide additional mesh constraints, including Alpha boundaries. Pin weights use rest positions, capture zones and Bind Regions; R389 supplies fallback weights for otherwise unbound pins. Bone motion is routed through mesh constraints rather than applying the same deformation twice. Manual pin offsets and animation remain available. Selecting a bone displays weighted pins, with weight-dependent markers and hover details.

Ordinary drag deforms the mesh and may key the pin. Ctrl+drag relocates its attachment across linked mesh keys instead of authoring a normal deformation key. Relocating a pin in an already deformed mesh can change the resulting shape slightly. The first pin created in a posed rig may use an approximate inverse rest position.

## Acceptance pending

Check Alpha silhouettes with holes and thin leaves, Grid/Alpha and Classic/ARAP switching, both binding switches independently and together, pin relocation across animated keys, save/reopen and posed marker alignment. No new build, benchmark or visual parity test is claimed by R392.
