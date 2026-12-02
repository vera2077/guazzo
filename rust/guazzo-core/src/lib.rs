//! Native Rust port of the Guazzo image engine.
//!
//! The TypeScript app in `app/src` stays the reference implementation until a
//! unit here passes its recorded behavior; `src/engine/*.test.ts` remains the
//! source of truth for semantics.

pub mod adjust;
pub mod autosave;
pub mod bgerase;
pub mod blend;
pub mod brushsettings;
pub mod colourreplace;
pub mod docmeta;
pub mod document;
pub mod effects;
pub mod effects_bake;
pub mod exportlimit;
pub mod fillgradient;
pub mod fillpattern;
pub mod filter;
pub mod filter_stack;
pub mod filters2;
pub mod flood;
pub mod full_transform;
pub mod gradient;
pub mod heal;
pub mod histogram;
pub mod history;
pub mod imageops;
pub mod io;
pub mod jsmath;
pub mod lookuptable;
pub mod magnetic;
pub mod mask;
pub mod mix;
pub mod r#move;
pub mod paint;
pub mod patch;
pub mod path;
pub mod perspective;
pub mod place;
pub mod plane;
pub mod polyselect;
pub mod refine;
pub mod resize;
pub mod retouch;
pub mod sample;
pub mod selective;
pub mod selectops;
pub mod shapes;
pub mod smart;
pub mod textmap;
pub mod textruns;
pub mod textspans;
pub mod tiff;
pub mod tile;
pub mod tone;
pub mod transform;

pub const TILE: usize = 256;
