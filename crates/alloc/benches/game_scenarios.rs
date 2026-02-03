//! Alternative game scenarios for benchmarking different allocation patterns.
//!
//! These scenarios stress different aspects of allocator performance:
//! - PerFrameAllocation: Frame-based temporary allocations with bulk reset (tests Arena/Stack)
//! - ParticleHeavyGame: Many small, short-lived allocations (tests Pool efficiency)
//! - BurstyAllocationGame: Periodic bursts of allocations (tests growth strategies)

use saga_core::num;
use std::{
	alloc::Layout,
	fmt::Debug,
	hint::black_box,
	ops::{Deref, DerefMut},
	ptr::NonNull,
	time::{Duration, Instant},
};

use glam::{Quat, Vec3};
use rand::Rng;

use saga_alloc::{
	AllocError,
	Allocator,
	Global,
	Resettable,
	allocator::{NamedAllocator, ResetHint, Unsupported, policies, pool::PoolAllocator},
	boxed::Box,
	collections::{self, Vec},
};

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
		if self.frame_count == 0 { Duration::ZERO } else { self.total_time / self.frame_count }
	}
}

// ============================================================================
// Per-Frame Allocation Scenario
// ============================================================================

/// Configuration for the per-frame allocation scenario.
#[derive(Debug, Clone)]
pub struct PerFrameConfig {
	/// Minimum objects to allocate per frame
	pub min_objects: usize,
	/// Maximum objects to allocate per frame
	pub max_objects: usize,
	/// Minimum object size in bytes
	pub min_size: usize,
	/// Maximum object size in bytes
	pub max_size: usize,
	/// Number of frames to simulate
	pub frame_count: u32,
}

impl Default for PerFrameConfig {
	fn default() -> Self {
		Self {
			min_objects: 500,
			max_objects: 1000,
			min_size: 32,
			max_size: 256,
			frame_count: 60, // 1 second at 60 FPS
		}
	}
}

/// A temporary object allocated during per-frame processing.
#[derive(Debug, Clone)]
pub struct FrameTemporary {
	pub data: [u8; 256], // Max size for temporary data
}

impl FrameTemporary {
	pub const LAYOUT: Layout = Layout::new::<Self>();

	pub fn new() -> Self { Self { data: [0u8; 256] } }

	/// Simulate some computation on the data
	pub fn process(&mut self, seed: u8) {
		for byte in &mut self.data {
			*byte = byte.wrapping_add(seed);
		}
	}
}

// ============================================================================
// Varied-Size Frame Temporaries (for enhanced per-frame benchmark)
// ============================================================================

/// Small temporary (32 bytes) - collision results, ray hits, event data
#[derive(Debug, Clone, Copy)]
pub struct SmallTemp {
	pub data: [u8; 32],
}

impl SmallTemp {
	pub const LAYOUT: Layout = Layout::new::<Self>();

	pub fn new() -> Self { Self { data: [0u8; 32] } }

	pub fn process(&mut self, seed: u8) {
		for byte in &mut self.data {
			*byte = byte.wrapping_add(seed);
		}
	}
}

/// Medium temporary (256 bytes) - transform matrices, particle data
#[derive(Debug, Clone, Copy)]
pub struct MediumTemp {
	pub data: [u8; 256],
}

impl MediumTemp {
	pub const LAYOUT: Layout = Layout::new::<Self>();

	pub fn new() -> Self { Self { data: [0u8; 256] } }

	pub fn process(&mut self, seed: u8) {
		for byte in &mut self.data {
			*byte = byte.wrapping_add(seed);
		}
	}
}

/// Large temporary (1024 bytes) - mesh data, texture descriptors
#[derive(Debug, Clone, Copy)]
pub struct LargeTemp {
	pub data: [u8; 1024],
}

impl LargeTemp {
	pub const LAYOUT: Layout = Layout::new::<Self>();

	pub fn new() -> Self { Self { data: [0u8; 1024] } }

	pub fn process(&mut self, seed: u8) {
		for byte in &mut self.data {
			*byte = byte.wrapping_add(seed);
		}
	}
}

pub const SMALL_COUNT: usize = 100;
pub const MEDIUM_COUNT: usize = 50;
pub const LARGE_COUNT: usize = 10;

/// Runs the per-frame allocation scenario.
///
/// This scenario simulates frame-based temporary allocations common in rendering
/// and physics systems. Each frame allocates 500-1000 small objects, uses them
/// for computation, then the allocator is reset for the next frame.
///
/// This pattern is ideal for Arena or Stack allocators that support bulk reset.
pub fn run_frame(mut allocator: impl Allocator, config: &PerFrameConfig) -> GameMetrics {
	let mut rng = rand::rng();
	let target_frame_time = Duration::from_secs_f32(1.0 / 60.0);

	let mut metrics = GameMetrics {
		min_frame_time: Duration::MAX,
		max_frame_time: Duration::ZERO,
		total_time: Duration::ZERO,
		frame_count: 0,
	};

	let frame_start = Instant::now();

	// Determine number of objects for this frame
	let num_objects = rng.random_range(config.min_objects..=config.max_objects);

	for _ in 0..config.frame_count {
		// Allocate temporary objects for this frame
		let mut temporaries = Vec::<FrameTemporary, _>::with_capacity_in(num_objects, &allocator);

		for _ in 0..num_objects {
			let mut temp = FrameTemporary::new();
			temp.process(rng.random::<u8>());
			temporaries.push(temp);
		}

		// Simulate some work with the temporaries
		let mut sum: u64 = 0;
		for temp in temporaries.iter() {
			sum = sum.wrapping_add(temp.data.iter().map(|&b| b as u64).sum::<u64>());
		}
		black_box(sum);

		// Simulate some varied-size allocations
		for _ in 0..num_objects {
			let mut buffer = black_box(Box::<[u8], _>::new_uninit_slice_in(
				rng.random_range(config.min_size..=config.max_size),
				&allocator,
			));

			for byte in buffer.iter_mut() {
				unsafe { byte.as_mut_ptr().write(rng.random::<u8>()) };
			}
		}

		let mut small_temps = Vec::with_capacity_in(SMALL_COUNT, &allocator);
		for _ in 0..SMALL_COUNT {
			let mut temp = SmallTemp::new();
			temp.process(42);
			small_temps.push(temp);
		}
		black_box(&small_temps);

		let mut medium_temps = Vec::with_capacity_in(MEDIUM_COUNT, &allocator);
		for _ in 0..MEDIUM_COUNT {
			let mut temp = MediumTemp::new();
			temp.process(42);
			medium_temps.push(temp);
		}
		black_box(&medium_temps);

		let mut large_temps = Vec::with_capacity_in(LARGE_COUNT, &allocator);
		for _ in 0..LARGE_COUNT {
			let mut temp = LargeTemp::new();
			temp.process(42);
			large_temps.push(temp);
		}
		black_box(&large_temps);

		// Simulate some more varied-size allocations
		for _ in 0..num_objects {
			let mut buffer = black_box(Box::<[u8], _>::new_uninit_slice_in(
				rng.random_range(config.min_size..=config.max_size),
				&allocator,
			));

			for byte in buffer.iter_mut() {
				unsafe { byte.as_mut_ptr().write(rng.random::<u8>()) };
			}
		}
	}

	let frame_elapsed = frame_start.elapsed();
	metrics = GameMetrics {
		min_frame_time: metrics.min_frame_time.min(frame_elapsed),
		max_frame_time: metrics.max_frame_time.max(frame_elapsed),
		total_time: metrics.total_time + frame_elapsed,
		frame_count: metrics.frame_count + 1,
	};

	metrics
}

// ============================================================================
// Particle-Heavy Game Scenario
// ============================================================================

/// A simple particle for the particle-heavy benchmark.
#[derive(Debug, Clone, Copy)]
pub struct BenchParticle {
	pub position: Vec3,
	pub velocity: Vec3,
	pub lifetime: f32,
	pub color: [u8; 4],
}

impl BenchParticle {
	pub const LAYOUT: Layout = Layout::new::<Self>();

	pub fn new(position: Vec3, velocity: Vec3, lifetime: f32) -> Self {
		Self {
			position,
			velocity,
			lifetime,
			color: [255, 255, 255, 255],
		}
	}

	pub fn update(&mut self, dt: f32) {
		self.position += self.velocity * dt;
		self.lifetime -= dt;
	}

	pub fn is_alive(&self) -> bool { self.lifetime > 0.0 }
}

/// Configuration for the particle-heavy game scenario.
#[derive(Debug, Clone)]
pub struct ParticleHeavyConfig {
	/// Target number of active particles
	pub target_particle_count: usize,
	/// Particles spawned per second
	pub spawn_rate: f32,
	/// Min particle lifetime in seconds
	pub min_lifetime: f32,
	/// Max particle lifetime in seconds
	pub max_lifetime: f32,
}

impl Default for ParticleHeavyConfig {
	fn default() -> Self {
		Self {
			target_particle_count: 5000,
			spawn_rate: 500.0,
			min_lifetime: 0.5,
			max_lifetime: 2.0,
		}
	}
}

/// Runs the particle-heavy game scenario.
///
/// This scenario creates many small, short-lived allocations - ideal for testing
/// PoolAllocator and Arena performance.
pub fn run_particle_heavy<A: Allocator>(
	particle_allocator: A,
	config: &ParticleHeavyConfig,
	duration: Duration,
) -> GameMetrics {
	let mut rng = rand::rng();
	let mut particles = Vec::<_, _>::with_capacity_in(config.target_particle_count, Global);

	let start_time = Instant::now();
	let target_frame_time = Duration::from_secs_f32(1.0 / 60.0);

	let mut metrics = GameMetrics {
		min_frame_time: Duration::MAX,
		max_frame_time: Duration::ZERO,
		total_time: Duration::ZERO,
		frame_count: 0,
	};

	let mut spawn_accumulator = 0.0f32;

	while Instant::now().duration_since(start_time) < duration {
		let frame_start = Instant::now();
		let dt = target_frame_time.as_secs_f32();

		// Spawn new particles
		spawn_accumulator += config.spawn_rate * dt;
		while spawn_accumulator >= 1.0 && particles.len() < config.target_particle_count {
			let position = Vec3::new(rng.random_range(-10.0..10.0), 0.0, rng.random_range(-10.0..10.0));
			let velocity = Vec3::new(
				rng.random_range(-2.0..2.0),
				rng.random_range(1.0..5.0),
				rng.random_range(-2.0..2.0),
			);
			let lifetime = rng.random_range(config.min_lifetime..config.max_lifetime);

			particles.push(Box::new_in(
				BenchParticle::new(position, velocity, lifetime),
				&particle_allocator,
			));
			spawn_accumulator -= 1.0;
		}

		// Update particles
		for particle in particles.iter_mut() {
			particle.update(dt);
		}

		// Remove dead particles (swap_remove for efficiency)
		let mut i = 0;
		while i < particles.len() {
			if !particles[i].is_alive() {
				particles.swap_remove(i);
			} else {
				i += 1;
			}
		}

		// Prevent optimization
		black_box(particles.len());

		let frame_elapsed = frame_start.elapsed();
		metrics = GameMetrics {
			min_frame_time: metrics.min_frame_time.min(frame_elapsed),
			max_frame_time: metrics.max_frame_time.max(frame_elapsed),
			total_time: metrics.total_time + frame_elapsed,
			frame_count: metrics.frame_count + 1,
		};

		// Frame pacing
		if frame_elapsed < target_frame_time {
			std::thread::sleep(target_frame_time - frame_elapsed);
		}
	}

	metrics
}

// ============================================================================
// Bursty Allocation Game Scenario
// ============================================================================

/// A larger entity used in burst allocations.
#[derive(Debug, Clone)]
pub struct BurstEntity {
	pub transform_position: Vec3,
	pub transform_rotation: Quat,
	pub transform_scale: Vec3,
	pub velocity: Vec3,
	pub health: f32,
	pub data: [u8; 128], // Extra data to make allocations larger
}

impl BurstEntity {
	pub const LAYOUT: Layout = Layout::new::<Self>();

	pub fn new(position: Vec3) -> Self {
		Self {
			transform_position: position,
			transform_rotation: Quat::IDENTITY,
			transform_scale: Vec3::ONE,
			velocity: Vec3::ZERO,
			health: 100.0,
			data: [0u8; 128],
		}
	}

	pub fn update(&mut self, dt: f32) { self.transform_position += self.velocity * dt; }
}

/// Small allocation used in bursts.
#[derive(Debug, Clone, Copy)]
pub struct SmallBurstItem {
	pub id: u32,
	pub value: f32,
}

impl SmallBurstItem {
	pub const LAYOUT: Layout = Layout::new::<Self>();
}

/// Medium allocation used in bursts.
#[derive(Debug, Clone)]
pub struct MediumBurstItem {
	pub id: u32,
	pub name: [u8; 64],
	pub values: [f32; 8],
}

impl MediumBurstItem {
	pub const LAYOUT: Layout = Layout::new::<Self>();
}

/// Configuration for the bursty allocation game scenario.
#[derive(Debug, Clone)]
pub struct BurstyConfig {
	/// Time between bursts in seconds
	pub burst_interval: f32,
	/// Number of large entities per burst
	pub large_entities_per_burst: usize,
	/// Number of medium items per burst
	pub medium_items_per_burst: usize,
	/// Number of small items per burst
	pub small_items_per_burst: usize,
	/// How long entities live before being deallocated
	pub entity_lifetime: f32,
}

impl Default for BurstyConfig {
	fn default() -> Self {
		Self {
			burst_interval: 2.0,
			large_entities_per_burst: 100,
			medium_items_per_burst: 200,
			small_items_per_burst: 300,
			entity_lifetime: 1.5,
		}
	}
}

/// Runs the bursty allocation game scenario.
///
/// This scenario creates periodic bursts of mixed-size allocations - ideal for
/// testing growth strategies, Fallback allocators, and pre-warming.
pub fn run_bursty(allocator: impl Allocator, config: &BurstyConfig, duration: Duration) -> GameMetrics {
	let mut rng = rand::rng();

	// Use separate vectors for different entity types to test mixed allocation patterns
	let mut large_entities = Vec::<BurstEntity, _>::new_in(&allocator);
	let mut entity_lifetimes = Vec::<f32, _>::new_in(&allocator);

	let start_time = Instant::now();
	let target_frame_time = Duration::from_secs_f32(1.0 / 60.0);

	let mut metrics = GameMetrics {
		min_frame_time: Duration::MAX,
		max_frame_time: Duration::ZERO,
		total_time: Duration::ZERO,
		frame_count: 0,
	};

	let mut burst_timer = 0.0f32;

	while Instant::now().duration_since(start_time) < duration {
		let frame_start = Instant::now();
		let dt = target_frame_time.as_secs_f32();

		{
			let mut medium_temp = Vec::<MediumBurstItem, _>::new_in(&allocator);
			let mut small_temp = Vec::<SmallBurstItem, _>::new_in(&allocator);

			burst_timer += dt;

			// Trigger burst
			if burst_timer >= config.burst_interval {
				burst_timer = 0.0;

				// Spawn large entities
				for _ in 0..config.large_entities_per_burst {
					let position = Vec3::new(rng.random_range(-50.0..50.0), 0.0, rng.random_range(-50.0..50.0));
					large_entities.push(BurstEntity::new(position));
					entity_lifetimes.push(config.entity_lifetime);
				}

				// Spawn medium items
				for i in 0..config.medium_items_per_burst {
					medium_temp.push(MediumBurstItem {
						id: i as u32,
						name: [0u8; 64],
						values: [0.0; 8],
					});
				}

				// Spawn small items
				for i in 0..config.small_items_per_burst {
					small_temp.push(SmallBurstItem {
						id: i as u32,
						value: rng.random(),
					});
				}
			}

			// Update large entities
			for entity in large_entities.iter_mut() {
				entity.update(dt);
			}

			// Update lifetimes and remove dead entities
			let mut i = 0;
			while i < entity_lifetimes.len() {
				entity_lifetimes[i] -= dt;
				if entity_lifetimes[i] <= 0.0 {
					large_entities.swap_remove(i);
					entity_lifetimes.swap_remove(i);
				} else {
					i += 1;
				}
			}
		}

		// Prevent optimization
		black_box(large_entities.len());

		let frame_elapsed = frame_start.elapsed();
		metrics = GameMetrics {
			min_frame_time: metrics.min_frame_time.min(frame_elapsed),
			max_frame_time: metrics.max_frame_time.max(frame_elapsed),
			total_time: metrics.total_time + frame_elapsed,
			frame_count: metrics.frame_count + 1,
		};

		// Frame pacing
		if frame_elapsed < target_frame_time {
			std::thread::sleep(target_frame_time - frame_elapsed);
		}
	}

	metrics
}

// ============================================================================
// Pool-specific variants using Box instead of Vec
// ============================================================================

/// Runs particle-heavy scenario optimized for pool allocators.
///
/// Unlike `run_particle_heavy`, this version uses individual Box allocations
/// for each particle instead of a Vec. This properly demonstrates pool allocator
/// performance since pools are designed for fixed-size individual allocations,
/// not dynamic arrays.
pub fn run_particle_heavy_pool<A: Allocator, GS: policies::Growth>(
	pool: &PoolAllocator<GS, A>,
	config: &ParticleHeavyConfig,
	duration: Duration,
) -> GameMetrics {
	use saga_alloc::boxed::Box;

	let mut rng = rand::rng();
	let mut particles = Vec::with_capacity(config.target_particle_count);

	let start_time = Instant::now();
	let target_frame_time = Duration::from_secs_f32(1.0 / 60.0);

	let mut metrics = GameMetrics {
		min_frame_time: Duration::MAX,
		max_frame_time: Duration::ZERO,
		total_time: Duration::ZERO,
		frame_count: 0,
	};

	let mut spawn_accumulator = 0.0f32;

	while Instant::now().duration_since(start_time) < duration {
		let frame_start = Instant::now();
		let dt = target_frame_time.as_secs_f32();

		// Spawn new particles - each particle is individually allocated from pool
		spawn_accumulator += config.spawn_rate * dt;
		while spawn_accumulator >= 1.0 && particles.len() < config.target_particle_count {
			let position = Vec3::new(rng.random_range(-10.0..10.0), 0.0, rng.random_range(-10.0..10.0));
			let velocity = Vec3::new(
				rng.random_range(-2.0..2.0),
				rng.random_range(1.0..5.0),
				rng.random_range(-2.0..2.0),
			);
			let lifetime = rng.random_range(config.min_lifetime..config.max_lifetime);

			// Box::new_in allocates from the pool
			particles.push(Box::new_in(BenchParticle::new(position, velocity, lifetime), pool));
			spawn_accumulator -= 1.0;
		}

		// Update particles
		for particle in particles.iter_mut() {
			particle.update(dt);
		}

		// Remove dead particles - Box is dropped, returning memory to pool
		let mut i = 0;
		while i < particles.len() {
			if !particles[i].is_alive() {
				particles.swap_remove(i);
			} else {
				i += 1;
			}
		}

		// Prevent optimization
		black_box(particles.len());

		let frame_elapsed = frame_start.elapsed();
		metrics = GameMetrics {
			min_frame_time: metrics.min_frame_time.min(frame_elapsed),
			max_frame_time: metrics.max_frame_time.max(frame_elapsed),
			total_time: metrics.total_time + frame_elapsed,
			frame_count: metrics.frame_count + 1,
		};

		// Frame pacing
		if frame_elapsed < target_frame_time {
			std::thread::sleep(target_frame_time - frame_elapsed);
		}
	}

	metrics
}

pub const POOL_REUSE_TOTAL_ALLOCS: usize = 1000;
pub const POOL_REUSE_DEALLOC_COUNT: usize = 500;
pub const POOL_REUSE_REALLOC_COUNT: usize = 500;

pub fn run_pool_reuse(allocator: impl Allocator) {
	// Phase 1: Allocate all
	let mut items = Vec::with_capacity(POOL_REUSE_TOTAL_ALLOCS);
	for i in 0..POOL_REUSE_TOTAL_ALLOCS {
		items.push(Box::new_in(
			BenchParticle::new(Vec3::new(i as f32, 0.0, 0.0), Vec3::ZERO, 1.0),
			&allocator,
		));
	}

	// Phase 2: Deallocate half
	for _ in items.drain(0..POOL_REUSE_DEALLOC_COUNT) {}

	// Phase 3: Reallocate (global must malloc new blocks)
	for i in 0..POOL_REUSE_REALLOC_COUNT {
		items.push(Box::new_in(
			BenchParticle::new(Vec3::new(i as f32, 0.0, 0.0), Vec3::ZERO, 1.0),
			&allocator,
		));
	}
}

// ============================================================================
// Resettable variants for allocators that support reset
// ============================================================================

/// Runs particle-heavy scenario with allocator reset between iterations.
pub fn run_particle_heavy_resettable<A>(
	allocator: &mut A,
	config: &ParticleHeavyConfig,
	duration: Duration,
) -> GameMetrics
where
	A: Allocator + Resettable + Clone,
{
	let metrics = run_particle_heavy(allocator.clone(), config, duration);
	let _ = allocator.reset(ResetHint::RetainCapacity);
	metrics
}

/// Runs bursty scenario with allocator reset between iterations.
pub fn run_bursty_resettable<A>(allocator: &mut A, config: &BurstyConfig, duration: Duration) -> GameMetrics
where
	A: Allocator + Resettable + Clone,
{
	let metrics = run_bursty(allocator.clone(), config, duration);
	let _ = allocator.reset(ResetHint::RetainCapacity);
	metrics
}

trait NamedResettableAllocator: NamedAllocator + Resettable {}
impl<A: NamedAllocator + Resettable> NamedResettableAllocator for A {}

trait ResettableAllocator: Allocator + Resettable {}
impl<A: Allocator + Resettable> ResettableAllocator for A {}

pub enum MaybeResettable<'a> {
	Resettable(&'a mut (dyn ResettableAllocator + 'a)),
	NonResettable(&'a mut (dyn Allocator + 'a)),
}

impl<'a> MaybeResettable<'a> {
	pub fn resettable<A: Allocator + Resettable + 'a>(alloc: &'a mut A) -> Self { Self::Resettable(alloc) }

	pub fn non_resettable<A: Allocator + 'a>(alloc: &'a mut A) -> Self { Self::NonResettable(alloc) }
}

impl MaybeResettable<'_> {
	pub fn inner(&self) -> &dyn Allocator {
		match self {
			Self::Resettable(alloc) => &**alloc,
			Self::NonResettable(alloc) => &**alloc,
		}
	}

	pub fn reset(&mut self, mode: ResetHint) -> Result<(), Unsupported> {
		if let Self::Resettable(alloc) = self {
			return alloc.reset(mode);
		}

		Err(Unsupported)
	}

	pub unsafe fn reset_unchecked(&self, hint: ResetHint) -> Result<(), Unsupported> {
		if let Self::Resettable(alloc) = self {
			return unsafe { alloc.reset_unchecked(hint) };
		}

		Err(Unsupported)
	}
}

impl Resettable for MaybeResettable<'_> {
	fn reset(&mut self, hint: ResetHint) -> Result<(), Unsupported> {
		if let Self::Resettable(alloc) = self {
			return alloc.reset(hint);
		}

		Err(Unsupported)
	}

	unsafe fn reset_unchecked(&self, hint: ResetHint) -> Result<(), Unsupported> {
		if let Self::Resettable(alloc) = self {
			return unsafe { alloc.reset_unchecked(hint) };
		}

		Err(Unsupported)
	}
}

unsafe impl Allocator for MaybeResettable<'_> {
	fn allocate(&self, layout: Layout) -> Result<std::ptr::NonNull<[u8]>, AllocError> { self.inner().allocate(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<std::ptr::NonNull<[u8]>, AllocError> {
		self.inner().allocate_zeroed(layout)
	}

	unsafe fn reallocate(
		&self,
		ptr: std::ptr::NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<std::ptr::NonNull<[u8]>, AllocError> {
		unsafe { self.inner().reallocate(ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: std::ptr::NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<std::ptr::NonNull<[u8]>, AllocError> {
		unsafe { self.inner().reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	unsafe fn resize(
		&self,
		ptr: std::ptr::NonNull<u8>,
		layout: Layout,
		new_size: std::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.inner().resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: std::ptr::NonNull<u8>,
		layout: Layout,
		new_size: std::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.inner().resize_zeroed(ptr, layout, new_size) }
	}

	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: Layout) {
		unsafe { self.inner().deallocate(ptr, layout) };
	}
}

impl<'a> Deref for MaybeResettable<'a> {
	type Target = dyn Allocator + 'a;

	fn deref(&self) -> &Self::Target {
		match self {
			Self::Resettable(alloc) => &**alloc,
			Self::NonResettable(alloc) => &**alloc,
		}
	}
}

impl<'a> DerefMut for MaybeResettable<'a> {
	fn deref_mut(&mut self) -> &mut Self::Target {
		match self {
			Self::Resettable(alloc) => &mut **alloc,
			Self::NonResettable(alloc) => &mut **alloc,
		}
	}
}
