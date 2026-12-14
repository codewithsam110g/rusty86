//! The parts of rusty86's windows that need no window to test: how a PC
//! screen is laid out for drawing, how keys become XT scan codes, and how
//! the speaker's samples become sound.

pub mod keys;
pub mod picture;
pub mod screen;
pub mod sound;
