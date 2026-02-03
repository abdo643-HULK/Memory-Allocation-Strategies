#[path = "E:/projects/saga/crates/alloc/benches/benchmark_common.rs"]
pub mod benchmark_common;
#[path = "E:/projects/saga/crates/alloc/benches/game.rs"]
pub mod game;
#[path = "E:/projects/saga/crates/alloc/benches/game_scenarios.rs"]
pub mod game_scenarios;

use std::{
	alloc::Layout,
	fmt::Debug,
	hint::black_box,
	io::{self, Write},
	ptr::NonNull,
	rc::Rc,
	time::{Duration, Instant},
};

use criterion::{Criterion, criterion_group, criterion_main};
use glam::Vec3;

use saga_alloc::{
	allocator::{
		Arena,
		BitmappedBuddyAllocator,
		DerefAdapter,
		FixedAllocator,
		FixedSizeAllocator,
		Global,
		Managed,
		ResetHint,
		StackAllocator,
		combinator::Fallback,
		fixed::{LocalFixedBufferAllocator, LocalFixedSizeAllocator},
		fixed_policies::Local,
		policies::{ExponentialGrowth, GrowForward, LinearGrowth},
		pool::{PoolAllocator, TypedPoolAllocator},
		stack::double_ended::{OwnedBottom, OwnedTop},
	},
	boxed::Box,
	collections::Vec,
	*,
};
use saga_core::mem;
use log::{Level, LevelFilter, Metadata, Record, debug, info};

use crate::{
	benchmark_common::sizes,
	game::{Transform, ecs, ecs::prelude::*, mc},
	game_scenarios::{
		BurstyConfig,
		FrameTemporary,
		LARGE_COUNT,
		MEDIUM_COUNT,
		MaybeResettable,
		POOL_REUSE_TOTAL_ALLOCS,
		ParticleHeavyConfig,
		SMALL_COUNT,
		run_pool_reuse,
	},
};

// criterion_main!(game_benches);
// criterion_group!(
// 	game_benches,
// 	// Existing benchmarks
// 	bench_naive,
// 	bench_system_optimized,
// 	bench_optimized,
// 	// New allocator configurations
// 	bench_typed_pools,
// 	bench_stack_allocator,
// 	bench_fallback,
// );

criterion_main!(scenario_benches);
criterion_group!(
	scenario_benches,
	// Grouped benchmarks for comparison charts
	bench_per_frame_group,
	bench_particle_group,
	bench_pool_reuse_group,
	bench_bursty_group,
	bench_throughput_group,
	// Separate allocation and deallocation throughput
	bench_allocation_throughput,
	bench_deallocation_throughput,
);

// https://johanmabille.github.io/blog/2014/12/06/aligned-memory-allocator/
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct MallocAllocator;

unsafe impl Allocator for MallocAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		unsafe extern "C" {
			unsafe fn malloc(size: usize) -> *mut u8;
			#[cfg(windows)]
			unsafe fn _aligned_malloc(size: usize, alignment: usize) -> *mut u8;
			#[cfg(not(windows))]
			unsafe fn aligned_alloc(alignment: usize, size: usize) -> *mut u8;
		}

		// NonNull::new(unsafe { malloc(layout.pad_to_align().size()) }).ok_or(AllocError)
		#[cfg(windows)]
		let ptr = unsafe { _aligned_malloc(layout.size(), layout.align()) };
		#[cfg(not(windows))]
		let ptr = unsafe { aligned_alloc(layout.align(), layout.size()) };

		Ok(NonNull::slice_from_raw_parts(
			NonNull::new(ptr).ok_or(AllocError)?,
			layout.size(),
		))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe extern "C" {
			unsafe fn free(ptr: *mut u8);
			#[cfg(windows)]
			unsafe fn _aligned_free(ptr: *mut u8);
		}

		#[cfg(windows)]
		unsafe {
			_aligned_free(ptr.as_ptr())
		};
		#[cfg(not(windows))]
		unsafe {
			free(ptr.as_ptr())
		};
	}
}

#[derive(Debug)]
struct CustomBenchmark {
	name: &'static str,
	benchmark_fn: fn() -> dhat::HeapStats,
}

inventory::collect!(CustomBenchmark);

const MAX_PLAYERS: usize = 10;
const MAX_INVENTORY_ITEMS: usize = 400;

fn bench_naive(c: &mut Criterion) {
	init_crash_logger();

	c.bench_function("naive", |b| {
		b.iter_custom(|iters| {
			let mut time = Time::default();
			for _ in 0..iters {
				(_, _, time) = bench_game(Global, Global, Global);
			}
			Duration::from_secs_f64(time.total)
		})
	});
}

fn bench_system_optimized(c: &mut Criterion) {
	c.bench_function("good", |b| {
		b.iter_custom(|iters| {
			let mut time = Time::default();

			let player_allocator_buffer =
				unsafe { FixedAllocator::<game::PlayerBundle, { MAX_PLAYERS * 10 }, Local, GrowForward>::new_uninit() };
			let mut player_allocator = Arena::<_, _>::new_in(ExponentialGrowth, &player_allocator_buffer);

			let item_allocator_buffer = unsafe {
				FixedAllocator::<game::ItemBundle, { MAX_INVENTORY_ITEMS * 3 }, Local, GrowForward>::new_uninit()
			};
			let mut item_allocator = Arena::<_, _>::new_in(ExponentialGrowth, &item_allocator_buffer);

			let mut arena_allocator = DerefAdapter::new(Rc::new(Arena::new(LinearGrowth)));

			for _ in 0..iters {
				(_, _, time) = bench_game(
					black_box(&player_allocator),
					black_box(&item_allocator),
					black_box(&arena_allocator),
				);

				Resettable::reset(&mut player_allocator, ResetHint::RetainCapacity);
				Resettable::reset(&mut item_allocator, ResetHint::RetainCapacity);
				Resettable::reset(arena_allocator.get_mut().unwrap(), ResetHint::RetainCapacity);
			}
			Duration::from_secs_f64(time.total)
		})
	});
}

fn bench_optimized(c: &mut Criterion) {
	c.bench_function("best", |b| {
		b.iter_custom(|iters| {
			let mut time = Time::default();
			let mut player_allocator =
				unsafe { FixedAllocator::<game::PlayerBundle, MAX_PLAYERS, Local, GrowForward>::new_uninit() };
			let mut item_allocator =
				unsafe { FixedAllocator::<game::ItemBundle, MAX_INVENTORY_ITEMS, Local, GrowForward>::new_uninit() };
			let mut arena_allocator = DerefAdapter::new(Rc::new(Arena::new(LinearGrowth)));

			for _ in 0..iters {
				(_, _, time) = bench_game(
					black_box(&player_allocator),
					black_box(&item_allocator),
					black_box(&arena_allocator),
				);
				player_allocator.reset(ResetHint::RetainCapacity);
				item_allocator.reset(ResetHint::RetainCapacity);
				Resettable::reset(arena_allocator.get_mut().unwrap(), ResetHint::RetainCapacity);
			}

			Duration::from_secs_f64(time.total)
		})
	});
}

// ============================================================================
// New Allocator Configuration Benchmarks
// ============================================================================

/// Benchmark using TypedPoolAllocator for player and item entities.
/// Pool allocators excel at fixed-size allocations with frequent reuse.
fn bench_typed_pools(c: &mut Criterion) {
	c.bench_function("typed_pools", |b| {
		b.iter_custom(|iters| {
			let mut time = Time::default();

			// TypedPoolAllocator automatically sizes blocks for the type
			let mut player_allocator =
				TypedPoolAllocator::<game::PlayerBundle, ExponentialGrowth, _>::with_capacity_in(
					ExponentialGrowth,
					MAX_PLAYERS * 2,
					MallocAllocator,
				)
				.unwrap();

			let mut item_allocator = TypedPoolAllocator::<game::ItemBundle, ExponentialGrowth, _>::with_capacity_in(
				ExponentialGrowth,
				MAX_INVENTORY_ITEMS * 2,
				MallocAllocator,
			)
			.unwrap();

			let mut particle_allocator = DerefAdapter::new(Rc::new(Arena::new(LinearGrowth)));

			for _ in 0..iters {
				(_, _, time) = bench_game(
					black_box(&player_allocator),
					black_box(&item_allocator),
					black_box(&particle_allocator),
				);
				// TypedPoolAllocator has its own reset() method
				let _ = player_allocator.reset();
				let _ = item_allocator.reset();
				Resettable::reset(particle_allocator.get_mut().unwrap(), ResetHint::RetainCapacity);
			}

			Duration::from_secs_f64(time.total)
		})
	});
}

/// Benchmark using StackAllocator for frame-based allocations.
/// Stack allocators are fast for LIFO allocation patterns.
fn bench_stack_allocator(c: &mut Criterion) {
	c.bench_function("stack_allocator", |b| {
		b.iter_custom(|iters| {
			let mut time = Time::default();

			// Pre-allocate stack with enough space
			let mut player_stack =
				StackAllocator::<MallocAllocator, GrowForward>::new(sizes::SMALL_ARENA_SIZE).unwrap();
			let mut item_stack = StackAllocator::<MallocAllocator, GrowForward>::new(sizes::MEDIUM_ARENA_SIZE).unwrap();
			let mut particle_allocator = DerefAdapter::new(Rc::new(Arena::new(LinearGrowth)));

			for _ in 0..iters {
				(_, _, time) = bench_game(
					black_box(&player_stack),
					black_box(&item_stack),
					black_box(&particle_allocator),
				);
				Resettable::reset(&mut player_stack, ResetHint::RetainCapacity);
				Resettable::reset(&mut item_stack, ResetHint::RetainCapacity);
				Resettable::reset(particle_allocator.get_mut().unwrap(), ResetHint::RetainCapacity);
			}

			Duration::from_secs_f64(time.total)
		})
	});
}

/// Benchmark using Fallback allocator (Fixed + MallocAllocator fallback).
/// Tests overflow handling when primary allocator runs out.
fn bench_fallback(c: &mut Criterion) {
	c.bench_function("fallback", |b| {
		b.iter_custom(|iters| {
			let mut time = Time::default();

			// Use FixedAllocator as primary, MallocAllocator as fallback
			let mut player_allocator = Fallback::new(
				unsafe { FixedAllocator::<game::PlayerBundle, MAX_PLAYERS>::new_uninit() },
				MallocAllocator,
			);

			let mut item_allocator = Fallback::new(
				unsafe { FixedAllocator::<game::ItemBundle, MAX_INVENTORY_ITEMS>::new_uninit() },
				MallocAllocator,
			);

			let mut particle_allocator = DerefAdapter::new(Rc::new(Arena::new(LinearGrowth)));

			for _ in 0..iters {
				(_, _, time) = bench_game(
					black_box(&player_allocator),
					black_box(&item_allocator),
					black_box(&particle_allocator),
				);
				// Only reset the primary allocator (FixedAllocator) - MallocAllocator doesn't support reset
				Resettable::reset(&mut player_allocator.primary, ResetHint::RetainCapacity);
				Resettable::reset(&mut item_allocator.primary, ResetHint::RetainCapacity);
				Resettable::reset(particle_allocator.get_mut().unwrap(), ResetHint::RetainCapacity);
			}

			Duration::from_secs_f64(time.total)
		})
	});
}

// ============================================================================
// Per-Frame Allocation Benchmarks (Grouped)
// ============================================================================

/// Grouped per-frame allocation benchmarks for comparison.
/// Tests varied allocation sizes per frame:
/// - 100x Small (32B): collision results, ray hits
/// - 50x Medium (256B): transform matrices, particle data
/// - 10x Large (1KB): mesh data, texture descriptors
/// - Frame temporaries: transient data needed only for the frame duration (vecs, buffers)
fn bench_per_frame_group(c: &mut Criterion) {
	use game_scenarios::{LargeTemp, MediumTemp, SmallTemp};

	let config = game_scenarios::PerFrameConfig {
		frame_count: 30,
		..Default::default()
	};

	// Calculate capacity needed for all allocations
	let capacity = SMALL_COUNT * SmallTemp::LAYOUT.size()
		+ MEDIUM_COUNT * MediumTemp::LAYOUT.size()
		+ LARGE_COUNT * LargeTemp::LAYOUT.size()
		+ config.max_objects * (config.frame_count as usize) * FrameTemporary::SIZE; // Extra buffer

	let mut group = c.benchmark_group("per_frame");

	// Global allocator baseline
	group.bench_function("global", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			let start = Instant::now();

			for _ in 0..iters {
				let metrics = game_scenarios::run_frame(Global, &config);
				// total += metrics.total_time;
			}

			// total
			start.elapsed()
		})
	});

	// Stack allocator - also good for LIFO patterns
	let mut arena = Arena::new(ExponentialGrowth);
	group.bench_function("arena", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			let start = Instant::now();

			for _ in 0..iters {
				let metrics = game_scenarios::run_frame(&mut arena, &config);
				// let start_reset = std::time::Instant::now();
				let _ = Resettable::reset(&mut arena, ResetHint::RetainCapacity);
				// let reset_duration = start_reset.elapsed();
				// total += metrics.total_time;
			}

			// total
			start.elapsed()
		})
	});

	// Arena allocator - ideal for frame-based allocations with bulk reset
	let mut arena_prealloc = Arena::with_capacity(ExponentialGrowth, capacity);
	group.bench_function("arena prealloc", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			let start = Instant::now();

			for _ in 0..iters {
				let metrics = game_scenarios::run_frame(&mut arena_prealloc, &config);
				// let start_reset = std::time::Instant::now();
				let _ = Resettable::reset(&mut arena_prealloc, ResetHint::RetainCapacity);
				// let reset_duration = start_reset.elapsed();
				// total += metrics.total_time;
			}

			// total
			start.elapsed()
		})
	});

	group.finish();
}

// ============================================================================
// Particle Benchmarks (Grouped) - Best variant per allocator
// ============================================================================

/// Grouped particle benchmarks using the best allocation pattern for each allocator:
/// - Global: Vec (amortizes malloc overhead across contiguous allocation)
/// - Arena: Managed trait (zero-overhead allocation + bulk reset)
/// - Pool: Managed trait (zero-overhead allocation + block reuse)
fn bench_particle_group(c: &mut Criterion) {
	use game_scenarios::BenchParticle;

	let count = 10_000;
	let mut group = c.benchmark_group("particle");

	let config = ParticleHeavyConfig::default();
	let mut duration = Duration::from_millis(200);

	// Global: Use Vec (best for global - amortizes malloc overhead)
	group.bench_function("global", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				let metrics = game_scenarios::run_particle_heavy(Global, &config, duration);
				total += metrics.total_time;
			}
			total
		})
	});

	// Arena: Use Managed trait (best for arena - zero-overhead + bulk reset)
	let mut particle_arena = Arena::with_capacity(ExponentialGrowth, count * BenchParticle::SIZE);
	group.bench_function("arena", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;

			for _ in 0..iters {
				let metrics = game_scenarios::run_particle_heavy(&particle_arena, &config, duration);
				let reset_start = Instant::now();
				unsafe { Resettable::reset(&mut particle_arena, ResetHint::RetainCapacity).unwrap_unchecked() };
				let reset_duration = reset_start.elapsed();
				total += metrics.total_time + reset_duration;
			}

			total
		})
	});

	// Pool: Use Managed trait (best for pool - zero-overhead + block reuse)
	let mut pool = PoolAllocator::<_, _>::try_with_capacity_in(
		BenchParticle::LAYOUT,
		ExponentialGrowth,
		count * 2,
		MallocAllocator,
	)
	.unwrap();

	group.bench_function("pool", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;

			for _ in 0..iters {
				let metrics = game_scenarios::run_particle_heavy(&pool, &config, duration);
				let reset_start = Instant::now();
				unsafe { Resettable::reset(&mut pool, ResetHint::RetainCapacity).unwrap_unchecked() };
				let reset_duration = reset_start.elapsed();
				total += metrics.total_time + reset_duration;
			}

			total
		})
	});

	group.finish();
}

// ============================================================================
// Pool Reuse Benchmark (Grouped)
// ============================================================================

/// Benchmark demonstrating pool allocator's free list benefit.
/// Tests allocate -> deallocate -> reallocate pattern where pool reuses freed blocks.
fn bench_pool_reuse_group(c: &mut Criterion) {
	use game_scenarios::BenchParticle;

	let mut group = c.benchmark_group("pool_reuse");

	// MallocAllocator allocator - must malloc/free each time
	group.bench_function("global", |b| {
		b.iter(|| run_pool_reuse(Global));
	});

	// Pool allocator - reuses freed blocks from free list
	let mut pool = PoolAllocator::<ExponentialGrowth, _>::try_with_capacity_in(
		BenchParticle::LAYOUT,
		ExponentialGrowth,
		POOL_REUSE_TOTAL_ALLOCS * 2,
		Global,
	)
	.unwrap();

	group.bench_function("pool", |b| {
		b.iter(|| {
			run_pool_reuse(&pool);
			// Reset pool for next iteration
			unsafe { Resettable::reset(&mut pool, ResetHint::RetainCapacity).unwrap_unchecked() };
		});
	});

	group.finish();
}

// ============================================================================
// Bursty Allocation Scenario Benchmarks (Grouped)
// ============================================================================

/// Grouped bursty allocation benchmarks for comparison.
/// Tests periodic bursts of mixed-size allocations.
fn bench_bursty_group(c: &mut Criterion) {
	let config = BurstyConfig::default();
	let duration = Duration::from_millis(300); // Must be > 2s to trigger at least one burst (burst_interval=2.0)

	let mut group = c.benchmark_group("bursty");

	// MallocAllocator allocator baseline
	group.bench_function("global", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				let metrics = game_scenarios::run_bursty(Global, &config, duration);
				total += metrics.total_time;
			}
			total
		})
	});

	// Pre-warmed Arena allocator
	let mut arena = Arena::with_capacity(ExponentialGrowth, sizes::LARGE_ARENA_SIZE);
	group.bench_function("arena_prewarm", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				let metrics = game_scenarios::run_bursty(&arena, &config, duration);
				let reset_start = Instant::now();
				unsafe { Resettable::reset(&mut arena, ResetHint::RetainCapacity).unwrap_unchecked() };
				let reset_duration = reset_start.elapsed();
				total += metrics.total_time + reset_duration;
			}
			total
		})
	});

	// Fallback allocator (Stack + MallocAllocator)
	let mut fallback_alloc = Fallback::new(
		LocalFixedBufferAllocator::<Global, GrowForward>::new(sizes::MEDIUM_ARENA_SIZE).unwrap(),
		Global,
	);

	group.bench_function("fallback", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				let metrics = game_scenarios::run_bursty(&fallback_alloc, &config, duration);
				let reset_start = Instant::now();
				unsafe { Resettable::reset(&mut fallback_alloc.primary, ResetHint::RetainCapacity).unwrap_unchecked() };
				let reset_duration = reset_start.elapsed();
				total += metrics.total_time + reset_duration;
			}
			total
		})
	});

	group.finish();
}

// ============================================================================
// Throughput Benchmark (with OOM Protection)
// ============================================================================

/// Benchmark measuring raw allocation throughput for various sizes.
/// Uses OOM protection: Global deallocates individually, Arena/Stack/Pool use reset.
fn bench_throughput_group(c: &mut Criterion) {
	const BATCH_SIZE: usize = 10_000;
	let sizes = [32usize, 256, 1024, 4096];

	for size in sizes {
		let layout = Layout::from_size_align(size, 8).unwrap();
		let capacity = size * BATCH_SIZE * 2;
		let group_name = std::format!("throughput_{}B", size);
		let mut group = c.benchmark_group(&group_name);

		// Global: must deallocate to prevent OOM
		group.bench_function("global", |b| {
			b.iter(|| {
				let mut ptrs = Vec::with_capacity(BATCH_SIZE);
				for _ in 0..BATCH_SIZE {
					ptrs.push(Global.allocate(layout).unwrap());
				}
				for ptr in ptrs {
					unsafe { Global.deallocate(ptr.cast(), layout) };
				}
			});
		});

		// Arena: allocate batch, then reset
		let mut arena = Arena::with_capacity(LinearGrowth, capacity);
		group.bench_function("arena", |b| {
			b.iter(|| {
				for _ in 0..BATCH_SIZE {
					black_box(Allocator::allocate(&arena, layout).unwrap());
				}
				unsafe { Resettable::reset(&mut arena, ResetHint::RetainCapacity).unwrap_unchecked() };
			});
		});

		// Stack: same pattern
		let mut stack = StackAllocator::<Global>::new(capacity).unwrap();
		group.bench_function("stack", |b| {
			b.iter(|| {
				for _ in 0..BATCH_SIZE {
					black_box(Allocator::allocate(&stack, layout).unwrap());
				}
				unsafe { Resettable::reset(&mut stack, ResetHint::RetainCapacity).unwrap_unchecked() };
			});
		});

		// Pool: only for sizes that match block size (pool works with fixed sizes)
		if size <= 256 {
			let mut pool =
				PoolAllocator::<_, Global>::try_with_capacity(layout, ExponentialGrowth, BATCH_SIZE * 2).unwrap();
			group.bench_function("pool", |b| {
				b.iter(|| {
					for _ in 0..BATCH_SIZE {
						black_box(Allocator::allocate(&pool, layout).unwrap());
					}
					unsafe { Resettable::reset(&mut pool, ResetHint::RetainCapacity).unwrap_unchecked() };
				});
			});
		}

		group.finish();
	}
}

// ============================================================================
// Allocation-Only Throughput Benchmark (excludes reset from timing)
// ============================================================================

/// Benchmark measuring pure allocation throughput without reset overhead.
/// Uses iter_custom to exclude reset operations from timing.
fn bench_allocation_throughput(c: &mut Criterion) {
	const BATCH_SIZE: usize = 10_000;
	let sizes = [32usize, 256, 1024, 4096];

	for size in sizes {
		let layout = Layout::from_size_align(size, 8).unwrap();
		let capacity = size * BATCH_SIZE * 2;
		let group_name = std::format!("alloc_throughput_{}B", size);
		let mut group = c.benchmark_group(&group_name);

		// Global: allocate+deallocate (no way to separate without OOM)
		let mut ptrs = Vec::with_capacity(BATCH_SIZE);
		group.bench_function("global", |b| {
			b.iter(|| {
				for _ in 0..BATCH_SIZE {
					ptrs.push(Global.allocate(layout).unwrap());
				}

				for ptr in ptrs.drain(..) {
					unsafe { Global.deallocate(ptr.cast(), layout) };
				}
			});
		});

		// Arena: measure allocations, reset outside timing
		let mut arena = Arena::with_capacity(LinearGrowth, capacity);
		group.bench_function("arena", |b| {
			b.iter_custom(|iters| {
				let mut total = Duration::ZERO;
				for _ in 0..iters {
					let start = Instant::now();
					for _ in 0..BATCH_SIZE {
						black_box(Allocator::allocate(&arena, layout).unwrap());
					}
					total += start.elapsed();
					unsafe { Resettable::reset(&mut arena, ResetHint::RetainCapacity).unwrap_unchecked() };
				}
				total
			});
		});

		// Stack: same pattern
		let mut stack = StackAllocator::<Global>::new(capacity).unwrap();
		group.bench_function("stack", |b| {
			b.iter_custom(|iters| {
				let mut total = Duration::ZERO;
				for _ in 0..iters {
					let start = Instant::now();
					for _ in 0..BATCH_SIZE {
						black_box(Allocator::allocate(&stack, layout).unwrap());
					}
					total += start.elapsed();
					unsafe { Resettable::reset(&mut stack, ResetHint::RetainCapacity).unwrap_unchecked() };
				}
				total
			});
		});

		// Pool (sizes <= 256B only)
		if size <= 256 {
			let mut pool =
				PoolAllocator::<_, Global>::try_with_capacity(layout, ExponentialGrowth, BATCH_SIZE * 2).unwrap();
			group.bench_function("pool", |b| {
				b.iter_custom(|iters| {
					let mut total = Duration::ZERO;
					for _ in 0..iters {
						let start = Instant::now();
						for _ in 0..BATCH_SIZE {
							black_box(Allocator::allocate(&pool, layout).unwrap());
						}
						total += start.elapsed();
						unsafe { Resettable::reset(&mut pool, ResetHint::RetainCapacity).unwrap_unchecked() };
					}
					total
				});
			});
		}

		// Buddy: power-of-2 allocations
		// let mut buddy = BitmappedBuddyAllocator::new(capacity, 32).unwrap();
		// group.bench_function("buddy", |b| {
		// 	b.iter_custom(|iters| {
		// 		let mut total = Duration::ZERO;
		// 		for _ in 0..iters {
		// 			let start = Instant::now();
		// 			for _ in 0..BATCH_SIZE {
		// 				black_box(Allocator::allocate(&buddy, layout).unwrap());
		// 			}
		// 			total += start.elapsed();
		// 			unsafe { Resettable::reset(&mut buddy, ResetHint::RetainCapacity).unwrap_unchecked() };
		// 		}
		// 		total
		// 	});
		// });

		group.finish();
	}
}

// ============================================================================
// Deallocation/Reset Throughput Benchmark (excludes allocation from timing)
// ============================================================================

/// Benchmark measuring pure deallocation/reset throughput without allocation overhead.
/// Uses iter_custom to exclude allocation operations from timing.
fn bench_deallocation_throughput(c: &mut Criterion) {
	const BATCH_SIZE: usize = 10_000;
	let layout = Layout::from_size_align(256, 8).unwrap();
	let capacity = 256 * BATCH_SIZE * 2;

	let mut group = c.benchmark_group("dealloc_throughput_256B");

	// Global individual deallocation
	let mut ptrs = Vec::with_capacity(BATCH_SIZE);
	group.bench_function("global_individual", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				for _ in 0..BATCH_SIZE {
					ptrs.push(Global.allocate(layout).unwrap());
				}
				let start = Instant::now();
				for ptr in ptrs.drain(..) {
					unsafe { Global.deallocate(ptr.cast(), layout) };
				}
				total += start.elapsed();
			}
			total
		});
	});

	// Arena reset (bulk)
	let mut arena = Arena::with_capacity(LinearGrowth, capacity);
	group.bench_function("arena_reset", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				for _ in 0..BATCH_SIZE {
					let _ = Allocator::allocate(&arena, layout).unwrap();
				}
				let start = Instant::now();
				unsafe { Resettable::reset(&mut arena, ResetHint::RetainCapacity).unwrap_unchecked() };
				total += start.elapsed();
			}
			total
		});
	});

	// Stack reset (bulk)
	let mut stack = StackAllocator::<Global>::new(capacity).unwrap();
	group.bench_function("stack_reset", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				for _ in 0..BATCH_SIZE {
					let _ = Allocator::allocate(&stack, layout).unwrap();
				}
				let start = Instant::now();
				unsafe { Resettable::reset(&mut stack, ResetHint::RetainCapacity).unwrap_unchecked() };
				total += start.elapsed();
			}
			total
		});
	});

	// Pool individual deallocation
	let mut pool = PoolAllocator::<_, Global>::try_with_capacity(layout, ExponentialGrowth, BATCH_SIZE * 2).unwrap();
	group.bench_function("pool_individual", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				let mut ptrs = std::vec::Vec::with_capacity(BATCH_SIZE);
				for _ in 0..BATCH_SIZE {
					ptrs.push(Allocator::allocate(&pool, layout).unwrap());
				}
				let start = Instant::now();
				for ptr in ptrs {
					unsafe { Allocator::deallocate(&pool, ptr.cast(), layout) };
				}
				total += start.elapsed();
			}
			total
		});
	});

	// Pool reset (bulk)
	group.bench_function("pool_reset", |b| {
		b.iter_custom(|iters| {
			let mut total = Duration::ZERO;
			for _ in 0..iters {
				for _ in 0..BATCH_SIZE {
					let _ = Allocator::allocate(&pool, layout).unwrap();
				}
				let start = Instant::now();
				unsafe { Resettable::reset(&mut pool, ResetHint::RetainCapacity).unwrap_unchecked() };
				total += start.elapsed();
			}
			total
		});
	});

	// Buddy individual deallocation
	// let mut buddy = BitmappedBuddyAllocator::new(capacity, 32).unwrap();
	// group.bench_function("buddy_individual", |b| {
	// 	b.iter_custom(|iters| {
	// 		let mut total = Duration::ZERO;
	// 		for _ in 0..iters {
	// 			let mut ptrs = std::vec::Vec::with_capacity(BATCH_SIZE);
	// 			for _ in 0..BATCH_SIZE {
	// 				ptrs.push(Allocator::allocate(&buddy, layout).unwrap());
	// 			}
	// 			let start = Instant::now();
	// 			for ptr in ptrs {
	// 				unsafe { Allocator::deallocate(&buddy, ptr.cast(), layout) };
	// 			}
	// 			total += start.elapsed();
	// 		}
	// 		total
	// 	});
	// });

	// Buddy reset (bulk)
	// group.bench_function("buddy_reset", |b| {
	// 	b.iter_custom(|iters| {
	// 		let mut total = Duration::ZERO;
	// 		for _ in 0..iters {
	// 			for _ in 0..BATCH_SIZE {
	// 				let _ = Allocator::allocate(&buddy, layout).unwrap();
	// 			}
	// 			let start = Instant::now();
	// 			unsafe { Resettable::reset(&mut buddy, ResetHint::RetainCapacity).unwrap_unchecked() };
	// 			total += start.elapsed();
	// 		}
	// 		total
	// 	});
	// });

	group.finish();
}

fn bench_game<'a>(
	player_alloc: impl Allocator + Debug + 'a,
	item_alloc: impl Allocator + Debug + 'a,
	particle_system_alloc: impl Allocator + Debug + Clone + 'a,
) -> (Duration, Duration, Time) {
	// let _profiler = dhat::Profiler::builder().testing().build();
	info!("Starting");

	let mut world = game::GameWorld::default();

	info!("Game world created");

	let arena = Rc::new(Arena::with_capacity_in(
		ExponentialGrowth,
		mem::Bytes::MiB(1).as_bytes(),
		&MallocAllocator as &dyn Allocator,
	));
	world
		.allocators
		.push(saga_alloc::cast_dyn!(Box::new_in(player_alloc, arena.clone())));
	world
		.allocators
		.push(saga_alloc::cast_dyn!(Box::new_in(item_alloc, arena.clone())));
	world
		.allocators
		.push(saga_alloc::cast_dyn!(Box::new_in(particle_system_alloc, arena.clone())));

	info!("Allocators {:#?} added to world", world.allocators);

	game::run(&mut world, Duration::from_secs(1))
	// dhat::HeapStats::get()
}

// #[global_allocator]
// static MC: mc::MemoryCoordinator = mc::MemoryCoordinator;

// fn bench_mc(c: &mut Criterion) {
// 	c.bench_function("bench_mc", |b| {
// 		b.iter(|| {
// 			MC.register_allocator(Box::new(mc::HeapAllocator::<MallocAllocator>::new()));
// 			let layout = Layout::from_size_align(1024, 8).unwrap();
// 			// let ptr = mc.allocate(layout).unwrap();
// 			// unsafe { mc.deallocate(ptr.cast(), layout) };
// 		})
// 	});
// }

fn test_bench(c: &mut Criterion) {
	use glam::Vec3;

	use saga_alloc::{
		Allocator,
		allocator::{
			Arena,
			FixedSizeAllocator,
			Global,
			policies::{ExponentialGrowth, LinearGrowth},
			pool::PoolAllocator,
			stack::double_ended::{OwnedBottom, OwnedTop},
		},
		boxed::Box,
		collections::Vec,
	};
	use log::info;

	use ecs::prelude::*;
	use game::{GameWorld, Transform};

	// test_log::env_logger::Builder::default()
	// 	.target(test_log::env_logger::fmt::Target::Stderr)
	// 	.filter_level(log::LevelFilter::Info)
	// 	.init();

	#[derive(Debug, Clone, PartialEq, Eq, Hash)]
	pub struct Name(pub std::string::String);
	impl Component for Name {}
	impl Name {
		pub fn new(name: &str) -> Self { Self(std::string::ToString::to_string(name)) }
	}

	let mut world = World::new();
	info!("World created");

	let player1 = world.spawn().add(Name::new("Jane")).id();
	info!("Player {} created", player1);

	info!("{}: Updating player", player1);
	world.entity(player1).add(Name::new("Joey")).add(Transform {
		position: Vec3::new(1.0, 2.0, 3.0),
		..Default::default()
	});
	info!("Player {} updated", player1);

	let player2 = world.spawn().id();
	info!("Player {} created", player2);
	world
		.entity(player2)
		.add(Transform {
			rotation: glam::Quat::from_rotation_x(90.0f32.to_radians()),
			..Default::default()
		})
		.add(Transform {
			rotation: glam::Quat::from_rotation_x(91.0f32.to_radians()),
			..Default::default()
		});
	info!("Player {}: updated", player2);

	info!("Querying world for Transform and Name components");
	for (name, transform) in world.query::<(&Name, &Transform)>().iter(&mut world) {
		info!("Entity with {name:?} has {transform:?}");
	}

	world.entity(player1).remove::<Name>().remove::<Transform>();
	info!("Player {} components removed", player1);

	info!("Querying world for Transform and Name components");
	for (name, transform) in world.query::<(&Name, &Transform)>().iter(&mut world) {
		info!("Entity with {name:?} has {transform:?}");
	}

	// world.remove_entity(player2);
	c.bench_function("test_bench", |b| {
		b.iter_custom(|iters| {
			let start = Instant::now();
			for _ in 0..iters {
				let entity = world.spawn().add(Name::new("Temp")).id();
				world.entity(entity).remove::<Name>();
				// world.remove_entity(entity);
			}
			start.elapsed()
		});
	});
}

pub fn init_crash_logger() {
	// _ = test_log::env_logger::Builder::default()
	// 	.target(test_log::env_logger::fmt::Target::Stderr)
	// 	.filter_level(log::LevelFilter::Trace)
	// 	.try_init();
}

/// The type used for the generated IDs.
#[macro_export]
macro_rules! define_type_id_family {
	($module_name:ident, $id_type:ty) => {
		// Use a private module to encapsulate the statics for this specific family.
		// The name is generated to be unique to avoid collisions.
		#[allow(non_snake_case)]
		mod $module_name {
			use saga_core::marker::PhantomData;

			use saga_sync::{
				SpinOnce,
				atomic::{AtomicUsize, Ordering, Primitive},
			};

			type IdType = $id_type;

			// This static counter is unique to this module, and therefore to this family.
			static FAMILY_COUNTER: AtomicUsize = AtomicUsize::new(0);

			/// A type ID generator family created by the `define_type_id_family!` macro.
			#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
			pub struct Generator;

			impl Generator {
				/// Gets the unique, consistent integer ID for a given type `T` within this family.
				pub fn get_id<T: 'static>() -> IdType {
					// This actually does not work we need a macro that generates a unique module name
					// to encapsulate the statics for this specific family.
					IdContainer::<T>::get_id()
				}
			}

			static ONCE: SpinOnce = SpinOnce::new();
			static ID: <IdType as Primitive>::Atomic = <IdType as Primitive>::Atomic::new(IdType::MAX);

			/// A generic container for the static ID of a single type `T` within this family.
			struct IdContainer<T: ?Sized> {
				_phantom: PhantomData<T>,
			}

			impl<T: 'static> IdContainer<T> {
				/// The core logic for getting an ID.
				fn get_id() -> IdType {
					ONCE.call_once(|| {
						// This logic runs exactly once for each unique combination of `T`
						// and this family. It fetches a new ID from this family's counter.
						let id = FAMILY_COUNTER.fetch_add(1, Ordering::Relaxed) as IdType;
						ID.store(id, Ordering::Relaxed);
					});
					// This is the zero-overhead hot path.
					ID.load(Ordering::Relaxed)
				}
			}
		}
	};
}
