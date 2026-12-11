//! Optional live transcript shown while a recording runs. It reads the
//! microphone through a tap and the system audio from the growing
//! `pw-record` file, and never stores anything.

pub mod mixer;
pub mod system_tail;
pub mod window;
