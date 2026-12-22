# Polka: raw reflections

The reflection and lighting work from Polka, for DLSS Ray Reconstruction, as our own changes only. It goes on top of
the VODKA v0.9.0 source, which is not in here and is needed to build it.

The game traces reflections on a half-size grid and filters them before Ray Reconstruction sees them, so what is
reflected comes out soft. With this they are traced at the full render size and handed on unfiltered, and Ray
Reconstruction cleans them, with guides for water and glass.

- `LARP_RR_RAW=1` at the start turns it on. It is off by default and needs DLSS with Ray Reconstruction.
- F12, or **Raw reflections** in the F10 graphics settings, switches it while you play.
- It costs some FPS.

## What is in here

- `patches/`: the whole change in two patches. In a VODKA v0.9.0 checkout: `git am <this repo>/patches/*.patch`
- `crates/`: the files the change adds, to read here. The patches already contain them.

## Credits and license

GPL-3.0-or-later, see `LICENSE`. Ported from [larp-more-better](https://github.com/larp-more-better/larp-more-better)
v0.8.1; the raw reflections are Beer by Foxhound's. The high memory priority for the guide textures is an idea from
VODKA pull request 5231.
