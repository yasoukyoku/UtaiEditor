// A child module stays inside rt through super and self.
#![allow(unused)]
use std::sync::atomic::AtomicBool;
fn up() { super::helper(); self::down(); }
fn down() {}
