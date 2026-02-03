use crate::{allocator::Global, Allocator};

use super::raw_vec::RawVec;

pub struct BitVec<A: Allocator = Global> {
	// data: Vec<u32, A>,
	data: RawVec<u32, A>,
	len: usize,
	max_len: usize,
}
