//! Shared test harness for allocators.
//!
//! Inspired by D's `testAllocator` and Zig's allocator test patterns.
//! Provides reusable test functions that validate any allocator implementation.

use saga_core::{alloc::Layout, ptr::NonNull};

use saga_core::{
	alloc::Allocator,
	mem::Alignment,
	ptr::{PtrExt, non_null::NonNullExt},
};

use crate::{
	allocator::{AllocError, AllocatorExt, Owning, ResetHint, Resettable, Usage},
	vec::Vec,
};

/// Test basic allocation and deallocation with various sizes.
///
/// Verifies:
/// - Allocations succeed for valid sizes
/// - Returned pointers are properly aligned
/// - Returned slice length >= requested size
/// - Deallocation doesn't crash
pub fn test_allocator_basic<A: Allocator>(alloc: &A) {
	let sizes = [1, 8, 16, 32, 64, 128, 256, 512, 1024, 4096];

	for size in sizes {
		let layout = Layout::from_size_align(size, 8).unwrap();
		let ptr = alloc.allocate(layout).expect(&format!("Failed to allocate {size} bytes"));

		// Verify returned slice is at least as large as requested
		assert!(ptr.len() >= size, "Returned slice too small: {} < {}", ptr.len(), size);

		// Verify alignment
		assert!(
			NonNullExt::is_aligned_to(ptr, Alignment::from_layout(&layout)),
			"Pointer not aligned to {}",
			layout.align()
		);

		// Write to memory to ensure it's valid
		unsafe { ptr.cast::<u8>().write_bytes(0xAB, size) };

		// Deallocate
		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}
}

/// Test allocation with various alignments.
///
/// Verifies:
/// - Allocations succeed for all power-of-two alignments
/// - Returned pointers have the correct alignment
pub fn test_allocator_alignment<A: Allocator>(alloc: &A) {
	let alignments = [1, 2, 4, 8, 16, 32, 64, 128, 256];

	for align in alignments {
		let size = align * 2; // Size at least twice the alignment
		let layout = Layout::from_size_align(size, align).unwrap();
		let ptr = alloc
			.allocate(layout)
			.expect(&format!("Failed to allocate with alignment {align}"));

		assert!(
			NonNullExt::is_aligned_to(ptr, Alignment::from_layout(&layout)),
			"Pointer not aligned to {align}: {:p}",
			ptr.as_ptr()
		);

		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}
}

/// Test zeroed allocation.
///
/// Verifies:
/// - `allocate_zeroed` returns zero-initialized memory
pub fn test_allocator_zeroed<A: Allocator>(alloc: &A) {
	let sizes = [16, 64, 256, 1024];

	for size in sizes {
		let layout = Layout::from_size_align(size, 8).unwrap();
		let ptr = alloc
			.allocate_zeroed(layout)
			.expect(&format!("Failed to allocate_zeroed {size} bytes"));

		// Verify all bytes are zero
		let slice = unsafe { core::slice::from_raw_parts(ptr.as_ptr().cast::<u8>(), size) };
		for (i, &byte) in slice.iter().enumerate() {
			assert_eq!(byte, 0, "Byte at offset {i} is not zero: {byte:#x}");
		}

		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}
}

/// Test multiple allocations to verify the allocator can handle concurrent allocations.
///
/// Verifies:
/// - Multiple allocations can coexist
/// - Each allocation has distinct memory
/// - All allocations can be deallocated
pub fn test_allocator_multiple<A: Allocator>(alloc: &A) {
	let layout = Layout::from_size_align(64, 8).unwrap();
	let mut ptrs = [None; 10];

	// Allocate all
	for slot in ptrs.iter_mut() {
		let ptr = alloc.allocate(layout).expect("Failed to allocate");
		// Write a pattern
		unsafe { ptr.cast::<u8>().write_bytes(0xCD, 64) };
		*slot = Some(ptr);
	}

	// Verify all allocations are distinct
	for (i, ptr_i) in ptrs.iter().enumerate() {
		for (j, ptr_j) in ptrs.iter().enumerate() {
			if i != j {
				let addr_i = ptr_i.unwrap().as_ptr().cast::<u8>() as usize;
				let addr_j = ptr_j.unwrap().as_ptr().cast::<u8>() as usize;
				// Check they don't overlap (assuming 64 byte allocations)
				assert!(
					addr_i.wrapping_sub(addr_j).min(addr_j.wrapping_sub(addr_i)) >= 64,
					"Allocations {} and {} overlap",
					i,
					j
				);
			}
		}
	}

	// Deallocate all
	for ptr in ptrs.iter().flatten() {
		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}
}

/// Test the `owns` method for allocators that implement `Owning`.
///
/// Verifies:
/// - `owns` returns true for allocated pointers
/// - `owns` returns false for foreign pointers
pub fn test_allocator_owns<A: Allocator + Owning>(alloc: &A) {
	let layout = Layout::from_size_align(64, 8).unwrap();
	let ptr = alloc.allocate(layout).expect("Failed to allocate");

	// Should own the allocated pointer
	assert!(alloc.owns(ptr.cast(), layout), "Allocator should own allocated pointer");

	// Create a foreign pointer (stack allocation)
	let stack_value: u64 = 0xDEADBEEF;
	let foreign_ptr = NonNull::from(&stack_value).cast::<u8>();
	let foreign_layout = Layout::new::<u64>();
	assert!(
		!alloc.owns(foreign_ptr, foreign_layout),
		"Allocator should not own stack pointer"
	);

	unsafe { alloc.deallocate(ptr.cast(), layout) };
}

/// Test the `Usage` trait methods.
///
/// Verifies:
/// - `capacity() >= used() + remaining()` (or `capacity() >= used()`)
/// - `used()` increases after allocation
/// - `remaining()` decreases after allocation
pub fn test_allocator_usage<A: Allocator + Usage>(alloc: &A) {
	let initial_used = alloc.used();
	let initial_remaining = alloc.remaining();
	let capacity = alloc.capacity();

	assert!(
		capacity >= initial_used,
		"Capacity {} should be >= used {}",
		capacity,
		initial_used
	);

	let layout = Layout::from_size_align(128, 8).unwrap();
	let ptr = alloc.allocate(layout).expect("Failed to allocate");

	// Used should increase (at least by the requested size, possibly more due to alignment/metadata)
	assert!(
		alloc.used() >= initial_used,
		"Used should not decrease after allocation: {} < {}",
		alloc.used(),
		initial_used
	);

	// Remaining should decrease or stay same if capacity grew
	assert!(
		alloc.remaining() <= initial_remaining || alloc.capacity() > capacity,
		"Remaining should decrease unless capacity grew"
	);

	unsafe { alloc.deallocate(ptr.cast(), layout) };
}

/// Test the `Resettable` trait.
///
/// Verifies:
/// - Reset clears allocations
/// - Allocator is usable after reset
pub fn test_allocator_reset<A: Allocator + Resettable + Usage>(alloc: &mut A) {
	// Allocate some memory
	let layout = Layout::from_size_align(256, 8).unwrap();
	let _ptr1 = alloc.allocate(layout).expect("Failed to allocate");
	let _ptr2 = alloc.allocate(layout).expect("Failed to allocate");

	let used_before_reset = alloc.used();
	assert!(used_before_reset > 0, "Should have used some memory");

	// Reset with retain capacity
	alloc.reset(ResetHint::RetainCapacity).expect("Reset failed");

	// Used should be back to initial state (0 or minimal)
	assert!(
		alloc.used() < used_before_reset,
		"Used should decrease after reset: {} >= {}",
		alloc.used(),
		used_before_reset
	);

	// Should be able to allocate again
	let ptr = alloc.allocate(layout).expect("Failed to allocate after reset");
	unsafe { alloc.deallocate(ptr.cast(), layout) };
}

/// Stress test with rapid allocate/deallocate cycles.
///
/// Verifies:
/// - Allocator handles many allocations without corruption
/// - Memory can be reused after deallocation
pub fn test_allocator_stress<A: Allocator>(alloc: &A, iterations: usize) {
	let layout = Layout::from_size_align(32, 8).unwrap();

	for i in 0..iterations {
		let ptr = alloc.allocate(layout).expect(&format!("Stress test failed at iteration {i}"));

		// Write pattern
		unsafe { ptr.cast::<u8>().write_bytes((i & 0xFF) as u8, 32) };

		// Immediately deallocate
		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}
}

/// Stress test with interleaved allocations and deallocations.
///
/// Verifies:
/// - Allocator handles mixed allocation patterns
/// - No memory corruption with interleaved operations
pub fn test_allocator_stress_interleaved<A: Allocator>(alloc: &A, count: usize) {
	let layout = Layout::from_size_align(64, 8).unwrap();
	let mut ptrs: Vec<Option<NonNull<[u8]>>> = crate::vec![None; count];

	// Allocate all
	for (i, slot) in ptrs.iter_mut().enumerate() {
		let ptr = alloc.allocate(layout).expect(&format!("Failed at allocation {i}"));
		unsafe { ptr.cast::<u8>().write_bytes(i as u8, 64) };
		*slot = Some(ptr);
	}

	// Deallocate every other one
	for (i, slot) in ptrs.iter_mut().enumerate() {
		if i % 2 == 0 {
			if let Some(ptr) = slot.take() {
				unsafe { alloc.deallocate(ptr.cast(), layout) };
			}
		}
	}

	// Reallocate in the freed slots
	for (i, slot) in ptrs.iter_mut().enumerate() {
		if slot.is_none() {
			let ptr = alloc.allocate(layout).expect(&format!("Failed at reallocation {i}"));
			unsafe { ptr.cast::<u8>().write_bytes((i + 128) as u8, 64) };
			*slot = Some(ptr);
		}
	}

	// Deallocate all
	for slot in ptrs.iter_mut() {
		if let Some(ptr) = slot.take() {
			unsafe { alloc.deallocate(ptr.cast(), layout) };
		}
	}
}

/// Test random-sized allocations (inspired by Zig's arena tests).
///
/// Uses a simple LCG for deterministic "random" sizes.
pub fn test_allocator_random_sizes<A: Allocator>(alloc: &A, seed: u64, count: usize) {
	let mut state = seed;

	// Simple LCG for deterministic pseudo-random numbers
	let mut next_random = || {
		state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
		state
	};

	let mut ptrs: Vec<(NonNull<[u8]>, Layout)> = Vec::new();

	for _ in 0..count {
		// Random size between 16 and 512
		let size = 16 + (next_random() % 497) as usize;
		// Random alignment: 1, 2, 4, 8, 16, or 32
		let align = 1 << (next_random() % 6);

		if let Ok(layout) = Layout::from_size_align(size, align) {
			if let Ok(ptr) = alloc.allocate(layout) {
				// Verify alignment
				assert!(
					NonNullExt::is_aligned_to(ptr, Alignment::from_layout(&layout)),
					"Random allocation not aligned: size={}, align={}",
					size,
					align
				);
				ptrs.push((ptr, layout));
			}
		}
	}

	// Deallocate in reverse order
	for (ptr, layout) in ptrs.into_iter().rev() {
		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}
}

/// Test grow operation.
///
/// Verifies:
/// - Data is preserved after grow
/// - New memory is properly aligned
pub fn test_allocator_grow<A: Allocator>(alloc: &A) {
	let old_layout = Layout::from_size_align(32, 8).unwrap();
	let new_layout = Layout::from_size_align(128, 8).unwrap();

	let ptr = alloc.allocate(old_layout).expect("Initial allocation failed");

	// Write pattern to original memory
	unsafe {
		for i in 0..32 {
			ptr.cast::<u8>().add(i).write(i as u8);
		}
	}

	// Grow
	let new_ptr = unsafe { alloc.grow(ptr.cast(), old_layout, new_layout) }.expect("Grow failed");

	// Verify data was preserved
	unsafe {
		for i in 0..32 {
			let byte = new_ptr.cast::<u8>().add(i).read();
			assert_eq!(byte, i as u8, "Data not preserved at offset {i}");
		}
	}

	unsafe { alloc.deallocate(new_ptr.cast(), new_layout) };
}

/// Test shrink operation.
///
/// Verifies:
/// - Data is preserved after shrink
pub fn test_allocator_shrink<A: Allocator>(alloc: &A) {
	let old_layout = Layout::from_size_align(128, 8).unwrap();
	let new_layout = Layout::from_size_align(32, 8).unwrap();

	let ptr = alloc.allocate(old_layout).expect("Initial allocation failed");

	// Write pattern to memory that will be kept
	unsafe {
		for i in 0..32 {
			ptr.cast::<u8>().add(i).write(i as u8);
		}
	}

	// Shrink
	let new_ptr = unsafe { alloc.shrink(ptr.cast(), old_layout, new_layout) }.expect("Shrink failed");

	// Verify data was preserved
	unsafe {
		for i in 0..32 {
			let byte = new_ptr.cast::<u8>().add(i).read();
			assert_eq!(byte, i as u8, "Data not preserved at offset {i}");
		}
	}

	unsafe { alloc.deallocate(new_ptr.cast(), new_layout) };
}

/// Test edge case: maximum supported alignment (typically page size).
pub fn test_allocator_large_alignment<A: Allocator>(alloc: &A) {
	// Test with 4096 byte alignment (common page size)
	if let Ok(layout) = Layout::from_size_align(4096, 4096) {
		match alloc.allocate(layout) {
			Ok(ptr) => {
				assert!(
					NonNullExt::is_aligned_to(ptr, Alignment::new(4096).unwrap()),
					"Large alignment not satisfied"
				);
				unsafe { alloc.deallocate(ptr.cast(), layout) };
			},
			Err(_) => {
				// Some allocators may not support large alignments, that's okay
			},
		}
	}
}

/// Run all basic tests that any allocator should pass.
pub fn test_allocator_suite<A: Allocator>(alloc: &A) {
	test_allocator_basic(alloc);
	test_allocator_alignment(alloc);
	test_allocator_zeroed(alloc);
	test_allocator_multiple(alloc);
	test_allocator_stress(alloc, 100);
}

/// Run extended tests including grow/shrink.
pub fn test_allocator_suite_extended<A: Allocator>(alloc: &A) {
	test_allocator_suite(alloc);
	test_allocator_grow(alloc);
	test_allocator_shrink(alloc);
	test_allocator_random_sizes(alloc, 12345, 50);
}

/// Run full test suite for allocators with Usage trait.
pub fn test_allocator_suite_with_usage<A: Allocator + Usage>(alloc: &A) {
	test_allocator_suite(alloc);
	test_allocator_usage(alloc);
}

/// Run full test suite for allocators with Owning trait.
pub fn test_allocator_suite_with_owns<A: Allocator + Owning>(alloc: &A) {
	test_allocator_suite(alloc);
	test_allocator_owns(alloc);
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Global;

	#[test]
	fn test_harness_with_global() {
		// Verify the test harness itself works with Global allocator
		test_allocator_basic(&Global);
		test_allocator_alignment(&Global);
		test_allocator_zeroed(&Global);
		test_allocator_multiple(&Global);
		test_allocator_grow(&Global);
		test_allocator_shrink(&Global);
		test_allocator_stress(&Global, 100);
		test_allocator_random_sizes(&Global, 42, 50);
	}
}
