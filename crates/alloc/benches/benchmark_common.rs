//! Shared infrastructure for game allocator benchmarks.

use std::{alloc::Layout, fmt::Debug, rc::Rc, time::Duration};

use saga_alloc::{
	Allocator,
	Resettable,
	allocator::{
		Arena,
		DerefAdapter,
		FixedAllocator,
		FixedSizeAllocator,
		Global,
		ResetHint,
		StackAllocator,
		combinator::Fallback,
		policies::{ExponentialGrowth, GrowForward, LinearGrowth},
		pool::{PoolAllocator, TypedPoolAllocator},
	},
};
use saga_core::mem::Bytes;

// Note: PlayerBundle and ItemBundle types are defined in game.rs
// We use Layout constants here to avoid circular dependencies

/// Trait combining Allocator + Debug for use in benchmarks.
pub trait BenchAllocator: Allocator + Debug {}
impl<A: Allocator + Debug> BenchAllocator for A {}

/// Trait for allocators that can be reset between benchmark iterations.
pub trait ResettableBenchAllocator: BenchAllocator + Resettable {}
impl<A: BenchAllocator + Resettable> ResettableBenchAllocator for A {}

/// Extended metrics for game benchmarks.
#[derive(Debug, Clone, Default)]
pub struct GameMetrics {
	pub min_frame_time: Duration,
	pub max_frame_time: Duration,
	pub total_time: Duration,
	pub frame_count: u32,
}

impl GameMetrics {
	pub fn avg_frame_time(&self) -> Duration {
		if self.frame_count == 0 {
			Duration::ZERO
		} else {
			self.total_time / self.frame_count
		}
	}
}

/// Constants for benchmark allocator sizing.
pub mod sizes {
	use saga_core::mem::Bytes;

	pub const MAX_PLAYERS: usize = 10;
	pub const MAX_ITEMS: usize = 400;
	pub const MAX_PARTICLES: usize = 5000;

	/// 1 GiB for large pre-allocated arenas
	pub const LARGE_ARENA_SIZE: usize = Bytes::GiB(1).as_bytes();
	/// 16 MiB for medium arenas
	pub const MEDIUM_ARENA_SIZE: usize = Bytes::MiB(16).as_bytes();
	/// 1 MiB for small arenas
	pub const SMALL_ARENA_SIZE: usize = Bytes::MiB(1).as_bytes();

	/// Threshold for segregator: allocations <= this go to pool, larger go to arena
	pub const SEGREGATOR_THRESHOLD: usize = 128;
}

/// Helper to create an Arena with exponential growth.
pub fn arena_exponential() -> Arena<ExponentialGrowth, Global> {
	Arena::new(ExponentialGrowth)
}

/// Helper to create an Arena with linear growth.
pub fn arena_linear() -> Arena<LinearGrowth, Global> {
	Arena::new(LinearGrowth)
}

/// Helper to create a pre-allocated Arena.
pub fn arena_preallocated(size: usize) -> Arena<ExponentialGrowth, Global> {
	Arena::with_capacity(ExponentialGrowth, size)
}

/// Helper to create a StackAllocator.
pub fn stack_allocator(size: usize) -> StackAllocator<Global, GrowForward> {
	StackAllocator::new(size).expect("Failed to create StackAllocator")
}

/// Helper to create a DerefAdapter wrapping an Rc<Arena> for particle systems.
pub fn particle_arena() -> DerefAdapter<Rc<Arena<LinearGrowth, Global>>> {
	DerefAdapter::new(Rc::new(Arena::new(LinearGrowth)))
}

/// Helper to create a particle arena with pre-allocated capacity.
pub fn particle_arena_preallocated(size: usize) -> DerefAdapter<Rc<Arena<LinearGrowth, Global>>> {
	DerefAdapter::new(Rc::new(Arena::with_capacity(LinearGrowth, size)))
}
