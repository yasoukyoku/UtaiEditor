// Real-time positive controls.
use std::{fs, sync::{Mutex}};
use crate::allowed::*;
fn callback() { let _ = Vec::<f32>::new(); println!("message"); panic!("failure"); }

use std::println as say;
use std as s;
extern crate std;
type Hidden = Vec<f32>;
fn other_forms() {
    say!(); s::fs::write(); Option::unwrap(x); x.map(Option::unwrap);
    Iterator::collect::<Vec<_>>(it); ToString::to_string(&x); x.map(str::to_owned);
    <Vec<f32>>::new(); <Box<_>>::new(x);
    debug_assert!(x); debug_assert_eq!(x,y); debug_assert_ne!(x,y); panic_any(x);
    thread::sleep(x); thread::Builder::new(); thread::scope(f);
    let q = '"'; println!();
}
#[path = "elsewhere.rs"] mod elsewhere;
include!("elsewhere.rs");
use crate::project::render;
mod inner_glob { #![allow(unused)] use std::sync::*; }
mod inner_nested { #![allow(unused)] use std::{fs}; }
mod inner_rename { #![allow(unused)] use std::vec::Vec as V; }
fn absolute() { ::utai_audio_engine::project::render(); }
#[cfg_attr(all(), path = "elsewhere.rs")] mod conditional;
fn misplaced_rt() { crate::project::rt::helper(); }
fn misplaced_crate_rt() { utai_audio_engine::project::rt::helper(); }
fn above_root() { super::project::render(); }
fn data_of_another_crate(format: crate::OutputFormat) {}
fn call(guard: &M) { guard.lock(); }
mod child;
