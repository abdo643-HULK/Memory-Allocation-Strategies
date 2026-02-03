#![allow(dead_code)]

use saga_core::{cell::Cell, mem::MaybeUninit};

#[derive(Debug)]
pub struct LruCache<K, V, const MAX_ELEMENTS: usize = 2> {
	keys: [MaybeUninit<K>; MAX_ELEMENTS],
	values: [MaybeUninit<V>; MAX_ELEMENTS],
	state: Cell<u8>,
}

impl<K: Eq, V, const MAX_ELEMENTS: usize> LruCache<K, V, MAX_ELEMENTS> {
	#[allow(clippy::as_conversions)]
	#[must_use]
	#[inline]
	pub const fn new() -> Self {
		debug_assert!(MAX_ELEMENTS > 0, "LruCache must have at least one element");
		debug_assert!(MAX_ELEMENTS.is_power_of_two(), "LruCache size must be a power of two");
		debug_assert!(
			MAX_ELEMENTS <= u8::MAX as usize,
			"LruCache size must be less than or equal to u8::MAX"
		);

		Self {
			keys: unsafe { MaybeUninit::uninit().assume_init() },
			values: unsafe { MaybeUninit::uninit().assume_init() },
			state: Cell::new(0),
		}
	}
}

impl<K: Eq, V, const MAX_ELEMENTS: usize> Default for LruCache<K, V, MAX_ELEMENTS> {
	#[inline]
	fn default() -> Self { Self::new() }
}
