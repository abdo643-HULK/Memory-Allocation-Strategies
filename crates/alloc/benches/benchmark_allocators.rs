use std::{
	alloc::Layout,
	hint::black_box,
	io::Write,
	mem::MaybeUninit,
	ops::Deref,
	str::FromStr,
	time::{Duration, Instant},
};

use criterion::{AxisScale, BenchmarkId, Criterion, PlotConfiguration, Throughput, criterion_group, criterion_main};
use rand::seq::{IndexedRandom, SliceRandom};

use saga_alloc::{
	Allocator,
	allocator::{
		Unsupported,
		combinator::Named,
		policies::{ExponentialGrowth, GrowBackward, GrowForward, Growth, LinearGrowth},
		pool::PoolAllocator,
		*,
	},
};
use saga_core::{
	defer,
	mem::{Alignment, Bytes},
	try_unwrap,
};
use log::LevelFilter;

criterion_group!(
	name = benches;
	config = Criterion::default()
		// .warm_up_time(Duration::from_nanos(1))
		// .measurement_time(Duration::from_secs(30))
		.sample_size(10);
	targets =
		bench_allocate,
		bench_random_allocate,
		bench_random_allocate_and_free,
		// bench_pool_allocator,
		// bench_single_allocation,
		// bench_single_deallocation,
		// bench_multiple_allocations,
		// bench_multiple_deallocations,
		// bench_random_allocations,
		// bench_random_deallocations,
);

criterion_main!(benches);

// const SIZES: &[usize; 13] = &[1, 2, 4, 8, 16, 32, 64, 256, 512, 1024, 2048, 4096, 8192];
// const LAYOUTS: &[Layout; SIZES.len()] = &{
// 	let mut i = 0;
// 	let mut layouts = [MaybeUninit::uninit(); SIZES.len()];
// 	loop {
// 		if i >= SIZES.len() {
// 			break;
// 		}

// 		layouts[i].write(try_unwrap!(Layout::from_size_align(SIZES[i], MAX_ALIGNMENT.as_usize())));
// 		i += 1;
// 	}

// 	unsafe { core::mem::transmute::<[MaybeUninit<Layout>; 13], [Layout; 13]>(layouts) }
// };
const MAX_ALIGNMENT: Alignment = Alignment::new(16).unwrap();
const LAYOUTS: &[Layout; 7] = unsafe {
	&[
		Layout::from_size_align_unchecked(32, MAX_ALIGNMENT.as_usize()),
		Layout::from_size_align_unchecked(64, MAX_ALIGNMENT.as_usize()),
		Layout::from_size_align_unchecked(256, MAX_ALIGNMENT.as_usize()),
		Layout::from_size_align_unchecked(512, MAX_ALIGNMENT.as_usize()),
		Layout::from_size_align_unchecked(1024, MAX_ALIGNMENT.as_usize()),
		Layout::from_size_align_unchecked(2048, MAX_ALIGNMENT.as_usize()),
		Layout::from_size_align_unchecked(4096, MAX_ALIGNMENT.as_usize()),
	]
};
const NUM_OF_RAND_ALLOCATIONS: usize = 1e5 as usize;
// const MAX_BLOCK_LAYOUT: Layout = try_unwrap!(Layout::from_size_align(8192, MAX_ALIGNMENT.as_usize()));
const MAX_BLOCK_LAYOUT: Layout = LAYOUTS[LAYOUTS.len() - 1];
const GIB: usize = Bytes::GiB(1).as_bytes();

pub struct ZigGrowth;
impl Growth for ZigGrowth {
	fn next_size(&self, current_size: usize, required_size: usize) -> Option<core::num::NonZeroUsize> {
		let big_enough_size = current_size + required_size;
		core::num::NonZeroUsize::new(big_enough_size + big_enough_size / 2)
	}
}

fn allocators<'a>(block_layout: Layout) -> Vec<MaybeResettable<'a>> {
	vec![
		MaybeResettable::non_resettable(Global.named("Global")),
		MaybeResettable::resettable(
			Arena::<_, Global>::new(ExponentialGrowth)
				.fused()
				.named("ArenaAllocator<Global, Exponential>"),
		),
		MaybeResettable::resettable(
			Arena::<_, Global>::with_capacity(ExponentialGrowth, GIB)
				.fused()
				.named("ArenaAllocator<Global, Exponential, 1GiB>"),
		),
		MaybeResettable::resettable(
			PoolAllocator::<_, Global>::new(block_layout, ExponentialGrowth)
				.fused()
				.named(String::leak(format!(
					"PoolAllocator<Global, Exponential, ({}, {}) Blocks>",
					block_layout.size(),
					block_layout.align()
				))),
		),
		MaybeResettable::resettable(
			PoolAllocator::<_, Global>::try_with_capacity(block_layout, LinearGrowth, GIB / block_layout.size())
				.unwrap()
				.fused()
				.named(String::leak(format!(
					"PoolAllocator<Global, Linear, ({}, {}) Blocks, 1GiB>",
					block_layout.size(),
					block_layout.align()
				))),
		),
		// MaybeResettable::non_resettable(Global.named("Global")),
		// MaybeResettable::resettable(
		// 	Arena::<Global>::new(ExponentialGrowth).named("ArenaAllocator<Global, Exponential>"),
		// ),
		// MaybeResettable::resettable(
		// 	Arena::<Global>::with_capacity(ExponentialGrowth, Bytes::MiB(16).as_bytes())
		// 		.fused()
		// 		.named("ArenaAllocator<Global, Exponential, 16MiB>"),
		// ),
		// MaybeResettable::resettable(
		// 	Arena::<Global>::with_capacity(ExponentialGrowth, GIB)
		// 		.fused()
		// 		.named("ArenaAllocator<Global, Exponential, 1GiB>"),
		// ),
		// MaybeResettable::resettable(
		// 	Arena::<Global, _>::with_capacity(LinearGrowth, GIB)
		// 		.fused()
		// 		.named("ArenaAllocator<Global, Linear, 1GiB>"),
		// ),
		// MaybeResettable::resettable(
		// 	StackAllocator::<Global, GrowForward>::new(GIB)
		// 		.unwrap()
		// 		.named("StackAllocator<Global, GrowForward, 1GiB>"),
		// ),
		// MaybeResettable::resettable(
		// 	StackAllocator::<Global, GrowBackward>::new(GIB)
		// 		.unwrap()
		// 		.named("StackAllocator<Global, GrowBackward, 1GiB>"),
		// ),
		// MaybeResettable::resettable(
		// 	PoolAllocator::<Global, _>::with_capacity(
		// 		block_layout,
		// 		ExponentialGrowth,
		// 		Bytes::MiB(16).as_bytes() / block_layout.size(),
		// 	)
		// 	.unwrap()
		// 	.fused()
		// 	.named("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>"),
		// ),
		// MaybeResettable::resettable(
		// 	PoolAllocator::<Global, _>::with_capacity(block_layout, LinearGrowth, GIB / block_layout.size())
		// 		.unwrap()
		// 		.fused()
		// 		.named("PoolAllocator<Global, Linear, (32, 8) Blocks, 1GiB>"),
		// ),
	]
}

fn multiple_allocations<A: Allocator + Resettable>(alloc: &mut A, iters: u64, layouts: &[Layout], time: &mut Instant) {
	for _ in 0..iters {
		for &layout in layouts {
			black_box(_ = alloc.allocate(layout));
		}

		let reset_time = Instant::now();
		alloc.reset(ResetHint::RetainCapacity);
		*time -= reset_time.elapsed();
	}
}

fn bench_allocate(c: &mut Criterion) {
	let mut group = c.benchmark_group("bench_multiple_allocations");
	for mut alloc in allocators(LAYOUTS[LAYOUTS.len() - 1]) {
		let name = alloc.to_string();
		for i in 0..LAYOUTS.len() {
			let layouts = &LAYOUTS[..i];
			let aggregate_sizes = layouts.iter().map(|l| l.size()).sum::<usize>() as u64;

			group.throughput(Throughput::Bytes(aggregate_sizes));
			group.bench_with_input(
				&name,
				// BenchmarkId::from_parameter(format!("{}-{}", alloc.inner().name(), aggregate_sizes)),
				layouts,
				|b, sizes| {
					b.iter_custom(|iters| {
						let mut start = Instant::now();
						multiple_allocations(&mut alloc, iters, sizes, &mut start);
						start.elapsed()
					});
				},
			);
		}
	}
	group.finish();
}

fn bench_random_allocate(c: &mut Criterion) {
	let mut random_layouts = Vec::with_capacity(NUM_OF_RAND_ALLOCATIONS);
	let mut deallocation_indices = Vec::with_capacity(NUM_OF_RAND_ALLOCATIONS / 4);
	for i in 0..random_layouts.capacity() {
		random_layouts.push(
			Layout::from_size_align(
				rand::random_range(1..=MAX_BLOCK_LAYOUT.size()),
				MAX_ALIGNMENT.as_usize(),
			)
			.unwrap(),
		);
		if rand::random_range(1..=4) == 1 {
			deallocation_indices.push(i);
		}
	}

	let mut group = c.benchmark_group("bench_multi_random_allocations");
	for mut alloc in allocators(MAX_BLOCK_LAYOUT) {
		let name = alloc.to_string();
		for i in (0..random_layouts.len()).step_by(10000) {
			let layouts = &random_layouts[..i];
			let aggregate_sizes = layouts.iter().map(|l| l.size()).sum::<usize>() as u64;

			group.throughput(Throughput::Bytes(aggregate_sizes));
			group.bench_with_input(
				&name,
				// BenchmarkId::from_parameter(format!("{}-{}", alloc.inner().name(), aggregate_sizes)),
				layouts,
				|b, layouts| {
					b.iter_custom(|iters| {
						let mut start = Instant::now();
						multiple_allocations(&mut alloc, iters, layouts, &mut start);
						start.elapsed()
					});
				},
			);
		}
	}
	group.finish();
}

fn bench_random_allocate_and_free(c: &mut Criterion) {
	fn multi_random_allocations_and_frees(
		alloc: &mut (impl Allocator + Resettable),
		iters: u64,
		layouts: &[Layout],
		time: &mut Instant,
		deallocation_indices: &[usize],
	) {
		let mut addresses = Vec::with_capacity(deallocation_indices.len());
		let mut deallocation_indices_iter = deallocation_indices.iter().copied().peekable();
		for _ in 0..iters {
			for (i, &layout) in layouts.iter().enumerate() {
				let ptr = alloc.allocate(layout);

				let start = Instant::now();
				if deallocation_indices_iter.peek() == Some(&i) {
					addresses.push(ptr);
					deallocation_indices_iter.next();
				}
				*time -= start.elapsed();
			}

			for addr in addresses.drain(..).flatten() {
				unsafe { alloc.deallocate(addr.cast(), layouts[0]) };
			}

			for &layout in layouts {
				black_box(_ = alloc.allocate(layout));
			}

			let reset_time = Instant::now();
			alloc.reset(ResetHint::RetainCapacity);
			addresses.clear();
			deallocation_indices_iter = deallocation_indices.iter().copied().peekable();
			*time -= reset_time.elapsed();
		}
	}

	let mut random_layouts = Vec::with_capacity(NUM_OF_RAND_ALLOCATIONS);
	let mut deallocation_indices = Vec::with_capacity(NUM_OF_RAND_ALLOCATIONS / 4);
	for i in 0..random_layouts.capacity() {
		random_layouts.push(
			Layout::from_size_align(
				rand::random_range(1..=MAX_BLOCK_LAYOUT.size()),
				MAX_ALIGNMENT.as_usize(),
			)
			.unwrap(),
		);
		if rand::random_range(1..=4) == 1 {
			deallocation_indices.push(i);
		}
	}

	let mut group = c.benchmark_group("bench_multi_random_allocations");
	for mut alloc in allocators(MAX_BLOCK_LAYOUT) {
		let name = alloc.inner().to_string();
		for i in (0..random_layouts.len()).step_by(10000) {
			let layouts = &random_layouts[..i];
			let aggregate_sizes = layouts.iter().map(|l| l.size()).sum::<usize>() as u64;

			group.throughput(Throughput::Bytes(aggregate_sizes));
			group.bench_with_input(
				&name,
				// BenchmarkId::from_parameter(format!("{}-{}", alloc.inner().name(), aggregate_sizes)),
				layouts,
				|b, layouts| {
					b.iter_custom(|iters| {
						let mut start = Instant::now();
						multiple_allocations(&mut alloc, iters, layouts, &mut start);
						start.elapsed()
					});
				},
			);
		}
	}
	group.finish();
}

// BENCHMARK(Allocate_CAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);
// BENCHMARK(Allocate_LinearAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);
// BENCHMARK(Allocate_StackAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);
// BENCHMARK(Allocate_PoolAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);
// BENCHMARK(Allocate_FreeListAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);
// BENCHMARK(Allocate_FreeTreeAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);
// BENCHMARK(Allocate_BuddyAllocator)->DenseRange(1, 13, 1)->Unit(benchmark::kMillisecond);

// BENCHMARK(RandomAllocate_CAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocate_LinearAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocate_StackAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocate_PoolAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocate_FreeListAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocate_FreeTreeAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocate_BuddyAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);

// BENCHMARK(RandomAllocateAndFree_CAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocateAndFree_LinearAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocateAndFree_StackAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocateAndFree_PoolAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocateAndFree_FreeListAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocateAndFree_FreeTreeAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);
// BENCHMARK(RandomAllocateAndFree_BuddyAllocator)->DenseRange(0, s_NumOfRandAllocations, 10000)->Unit(benchmark::kMillisecond);

fn bench_pool_allocator(c: &mut Criterion) {
	// test_log::env_logger::builder()
	// 	.filter_level(LevelFilter::Debug)
	// 	.target(test_log::env_logger::Target::Stdout)
	// 	.init();

	let layout = LAYOUTS[0];
	let mut alloc = Arena::new(ExponentialGrowth)
		.fused()
		.named("ArenaAllocator<Global, Exponential>");
	// let alloc =
	// PoolAllocator::<Global, _>::with_capacity(layout, ExponentialGrowth, Bytes::MiB(16).as_bytes() / layout.size())
	// 	.unwrap()
	// 	.fused()
	// 	.named("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>");

	let mut group = c.benchmark_group("bench_pool_allocator");
	group.sampling_mode(criterion::SamplingMode::Linear);
	group.warm_up_time(Duration::from_nanos(10));

	group.bench_function("bench_pool_allocator", |b| {
		b.iter_custom(|iters| {
			let start = Instant::now();

			for _ in 0..iters {
				black_box(alloc.allocate(black_box(layout)));
			}

			start.elapsed()
		});
	});
}

trait NamedResettableAllocator: NamedAllocator + Resettable {}
impl<A: NamedAllocator + Resettable> NamedResettableAllocator for A {}

fn bench_single_allocation(c: &mut Criterion) {
	test_log::env_logger::builder()
		.filter_level(LevelFilter::Debug)
		.target(test_log::env_logger::Target::Stdout)
		.init();
	log::set_max_level(LevelFilter::Off);
	defer!(std::io::stdout().flush().unwrap());

	let plot_config = PlotConfiguration::default().summary_scale(AxisScale::Linear);

	let mut group = c.benchmark_group("bench_single_allocation");
	// group.sampling_mode(criterion::SamplingMode::Flat);
	group.plot_config(plot_config);

	// for alloc in [
	// 	&Global,
	// 	&ArenaAllocator::<Global>::try_with_capacity(GIB).unwrap(),
	// 	&StackAllocator::<Global>::new(GIB).unwrap(),
	// 	&PoolAllocator::<Global>::with_capacity(LARGEST_LAYOUT, Bytes::MiB(16).as_bytes() / LARGEST_LAYOUT.size())
	// 		.unwrap(),
	// ] as [&dyn Allocator; _]

	let layout = LAYOUTS[0];
	for mut alloc in vec![
		// Box::new(Global.named("Global")),
		// Box::new(Arena::<Global>::new(ExponentialGrowth).named("ArenaAllocator<Global, Exponential>")),
		// Box::new(
		// 	Arena::<Global>::with_capacity(ExponentialGrowth, Bytes::MiB(16).as_bytes())
		// 		.named("ArenaAllocator<Global, Exponential, 16MiB>"),
		// ),
		// Box::new(
		// 	Arena::<Global>::with_capacity(ExponentialGrowth, GIB).named("ArenaAllocator<Global, Exponential, 1GiB>"),
		// ),
		// Box::new(Arena::<Global, _>::with_capacity(LinearGrowth, GIB).named("ArenaAllocator<Global, Linear, 1GiB>")),
		// Box::new(
		// 	StackAllocator::<Global, GrowForward>::new(GIB)
		// 		.unwrap()
		// 		.named("StackAllocator<Global, GrowForward, 1GiB>"),
		// ),
		// Box::new(
		// 	StackAllocator::<Global, GrowBackward>::new(GIB)
		// 		.unwrap()
		// 		.named("StackAllocator<Global, GrowBackward, 1GiB>"),
		// ),
		// Box::new(
		// 	PoolAllocator::<Global, _>::with_capacity(
		// 		layout,
		// 		ExponentialGrowth,
		// 		Bytes::MiB(16).as_bytes() / layout.size(),
		// 	)
		// 	.unwrap()
		// 	.named("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>"),
		// ),
		// Box::new(
		// 	PoolAllocator::<Global, _>::with_capacity(layout, LinearGrowth, GIB / layout.size())
		// 		.unwrap()
		// 		.named("PoolAllocator<Global, Linear, (32, 8) Blocks, 1GiB>"),
		// ),
		MaybeResettable::non_resettable(Global.named("Global")),
		MaybeResettable::resettable(Arena::new(ExponentialGrowth).named("ArenaAllocator<Global, Exponential>")),
		MaybeResettable::resettable(
			Arena::<_, Global>::with_capacity(ExponentialGrowth, Bytes::MiB(16).as_bytes())
				.fused()
				.named("ArenaAllocator<Global, Exponential, 16MiB>"),
		),
		MaybeResettable::resettable(
			Arena::<_, Global>::with_capacity(ExponentialGrowth, GIB)
				.fused()
				.named("ArenaAllocator<Global, Exponential, 1GiB>"),
		),
		MaybeResettable::resettable(
			Arena::<_, Global>::with_capacity(LinearGrowth, GIB)
				.fused()
				.named("ArenaAllocator<Global, Linear, 1GiB>"),
		),
		MaybeResettable::resettable(
			StackAllocator::<Global, GrowForward>::new(GIB)
				.unwrap()
				.named("StackAllocator<Global, GrowForward, 1GiB>"),
		),
		MaybeResettable::resettable(
			StackAllocator::<Global, GrowBackward>::new(GIB)
				.unwrap()
				.named("StackAllocator<Global, GrowBackward, 1GiB>"),
		),
		MaybeResettable::resettable(
			PoolAllocator::<_, Global>::try_with_capacity(
				layout,
				ExponentialGrowth,
				Bytes::MiB(16).as_bytes() / layout.size(),
			)
			.unwrap()
			.fused()
			.named("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>"),
		),
		MaybeResettable::resettable(
			PoolAllocator::<_, Global>::try_with_capacity(layout, LinearGrowth, GIB / layout.size())
				.unwrap()
				.fused()
				.named("PoolAllocator<Global, Linear, (32, 8) Blocks, 1GiB>"),
		),
	]
	.drain(..)
	{
		// if alloc.name().eq("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>")
		// 	|| alloc.name().eq("ArenaAllocator<Global, Exponential, 16MiB>")
		// {
		// 	log::set_max_level(LevelFilter::Debug);
		// }

		for &layout in LAYOUTS {
			group.bench_with_input(
				BenchmarkId::new(alloc.inner().to_string(), layout.size()),
				&layout,
				|b, &layout| {
					b.iter(|| {
						black_box({
							alloc.inner().allocate(layout);
						})
					});
				},
			);
		}

		// group.throughput(Throughput::Elements(elems.len() as u64));
		group.bench_with_input(alloc.inner().to_string(), &(), |b, input| {
			b.iter(|| {
				black_box({
					alloc.inner().allocate(layout);
				})
			});
		});

		if let MaybeResettable::Resettable(ref mut resettable) = alloc {
			resettable.reset(ResetHint::RetainCapacity);
		}

		// if alloc.name().eq("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>")
		// 	|| alloc.name().eq("ArenaAllocator<Global, Exponential, 16MiB>")
		// {
		// 	log::set_max_level(LevelFilter::Off);
		// }
	}

	group.finish();
}

fn bench_single_deallocation(c: &mut Criterion) {
	// test_log::env_logger::builder()
	// 	.filter_level(LevelFilter::Debug)
	// 	.target(test_log::env_logger::Target::Stdout)
	// 	.init();

	let layout = LAYOUTS[0];

	let mut group = c.benchmark_group("bench_single_deallocation");
	group.sampling_mode(criterion::SamplingMode::Flat);

	for alloc in vec![
		Box::new(Global.named("Global")) as Box<dyn NamedAllocator>,
		Box::new(Arena::new(ExponentialGrowth).named("ArenaAllocator<Global, Exponential>")),
		Box::new(
			Arena::try_with_capacity(ExponentialGrowth, GIB)
				.unwrap()
				.named("ArenaAllocator<Global, Exponential, 1GiB>"),
		),
		Box::new(
			Arena::try_with_capacity(LinearGrowth, GIB)
				.unwrap()
				.named("ArenaAllocator<Global, Linear, 1GiB>"),
		),
		Box::new(
			StackAllocator::<Global, GrowForward>::new(GIB)
				.unwrap()
				.named("StackAllocator<Global, GrowForward, 1GiB>"),
		) as Box<dyn NamedAllocator>,
		Box::new(
			StackAllocator::<Global, GrowBackward>::new(GIB)
				.unwrap()
				.named("StackAllocator<Global, GrowBackward, 1GiB>"),
		),
		Box::new(
			PoolAllocator::<_, Global>::try_with_capacity(
				layout,
				ExponentialGrowth,
				Bytes::MiB(16).as_bytes() / layout.size(),
			)
			.unwrap()
			.named("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>"),
		),
		Box::new(
			PoolAllocator::<_, Global>::try_with_capacity(
				layout,
				LinearGrowth,
				Bytes::GiB(1).as_bytes() / layout.size(),
			)
			.unwrap()
			.named("PoolAllocator<Global, Linear, (32, 8) Blocks, 1GiB>"),
		),
	]
	.drain(..)
	{
		group.bench_function(alloc.to_string(), |b| {
			b.iter_custom(|iters| {
				let mut ptrs = Vec::with_capacity(iters as usize);

				let start = Instant::now();

				for _ in 0..iters {
					ptrs.push(black_box(alloc.allocate(black_box(layout))));
				}

				for ptr in ptrs.into_iter().flatten().rev() {
					black_box(unsafe { alloc.deallocate(black_box(ptr.cast()), black_box(layout)) });
				}

				start.elapsed()
			});
		});
	}

	group.finish();
}

fn bench_multiple_allocations(c: &mut Criterion) {
	let mut group = c.benchmark_group("bench_multiple_allocations");
	group.sampling_mode(criterion::SamplingMode::Flat);

	for alloc in [
		Box::new(Global.named("Global")),
		Box::new(Arena::new(ExponentialGrowth).named("ArenaAllocator<Global, Exponential>")),
		Box::new(
			Arena::with_capacity(ExponentialGrowth, Bytes::MiB(16).as_bytes())
				.named("ArenaAllocator<Global, Exponential, 16MiB>"),
		),
		Box::new(Arena::with_capacity(ExponentialGrowth, GIB).named("ArenaAllocator<Global, Exponential, 1GiB>")),
		Box::new(Arena::with_capacity(LinearGrowth, GIB).named("ArenaAllocator<Global, Linear, 1GiB>")),
		Box::new(
			StackAllocator::<Global, GrowForward>::new(GIB)
				.unwrap()
				.named("StackAllocator<Global, GrowForward, 1GiB>"),
		),
		Box::new(
			StackAllocator::<Global, GrowBackward>::new(GIB)
				.unwrap()
				.named("StackAllocator<Global, GrowBackward, 1GiB>"),
		),
		Box::new(
			PoolAllocator::<_, Global>::try_with_capacity(
				MAX_BLOCK_LAYOUT,
				ExponentialGrowth,
				Bytes::MiB(16).as_bytes() / MAX_BLOCK_LAYOUT.size(),
			)
			.unwrap()
			.named("PoolAllocator<Global, Exponential, (32, 8) Blocks, 16MiB>"),
		),
		Box::new(
			PoolAllocator::<_, Global>::try_with_capacity(
				MAX_BLOCK_LAYOUT,
				LinearGrowth,
				GIB / MAX_BLOCK_LAYOUT.size(),
			)
			.unwrap()
			.named("PoolAllocator<Global, Linear, (32, 8) Blocks, 1GiB>"),
		),
	] as [Box<dyn NamedAllocator>; _]
	{
		struct LayoutDisplay(Layout);
		impl std::fmt::Display for LayoutDisplay {
			fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				write!(f, "Layout(size: {}, align: {})", self.0.size(), self.0.align())
			}
		}

		for &layout in LAYOUTS {
			group.bench_with_input(
				BenchmarkId::new(alloc.to_string(), LayoutDisplay(layout)),
				&layout,
				|b, &layout| {
					b.iter_custom(|iters| {
						let start = Instant::now();
						for _ in 0..iters {
							let _ = black_box(alloc.allocate(black_box(layout)));
						}
						start.elapsed()
					});
				},
			);
		}
	}

	group.finish();
}

fn bench_multiple_deallocations(c: &mut Criterion) {
	let mut group = c.benchmark_group("bench_multiple_deallocations");
	group.sampling_mode(criterion::SamplingMode::Flat);

	for alloc in [
		&Global.named("Global"),
		&Arena::<_, Global>::try_with_capacity(ExponentialGrowth, GIB)
			.unwrap()
			.named("ArenaAllocator<Global, Default, 1GiB>"),
		&StackAllocator::<Global>::new(GIB)
			.unwrap()
			.named("StackAllocator<Global, Default, 1GiB>"),
		&PoolAllocator::<_, Global>::try_with_capacity(
			MAX_BLOCK_LAYOUT,
			ExponentialGrowth,
			Bytes::MiB(16).as_bytes() / MAX_BLOCK_LAYOUT.size(),
		)
		.unwrap()
		.named("PoolAllocator<Global, Default, (32, 8) Blocks, 16MiB>"),
	] as [&dyn NamedAllocator; _]
	{
		for &layout in LAYOUTS {
			group.bench_function(format!("{}", alloc), |b| {
				b.iter_custom(|iters| {
					let mut ptrs = Vec::with_capacity(iters as usize);

					let start = Instant::now();

					for _ in 0..iters {
						ptrs.push(black_box(alloc.allocate(black_box(layout))));
					}
					for ptr in ptrs.into_iter().flatten().rev() {
						black_box(unsafe { alloc.deallocate(black_box(ptr.cast()), black_box(layout)) });
					}

					start.elapsed()
				});
			});
		}
	}

	group.finish();
}

fn bench_random_allocations(c: &mut Criterion) {
	let mut rng = rand::thread_rng();
	let mut group = c.benchmark_group("bench_random_allocations");
	group.sampling_mode(criterion::SamplingMode::Flat);

	for alloc in [
		&Global.named("Global"),
		&Arena::<ExponentialGrowth, Global>::try_with_capacity(ExponentialGrowth, GIB)
			.unwrap()
			.named("ArenaAllocator<Global, Default, 1GiB>"),
		&StackAllocator::<Global>::new(GIB)
			.unwrap()
			.named("StackAllocator<Global, Default, 1GiB>"),
		&PoolAllocator::<_, Global>::try_with_capacity(
			MAX_BLOCK_LAYOUT,
			ExponentialGrowth,
			Bytes::MiB(16).as_bytes() / MAX_BLOCK_LAYOUT.size(),
		)
		.unwrap()
		.named("PoolAllocator<Global, Default, (32, 8) Blocks, 16MiB>"),
	] as [&dyn NamedAllocator; _]
	{
		group.bench_function(format!("{}", alloc), |b| {
			b.iter(|| {
				let layout = unsafe { *LAYOUTS.choose(&mut rng).unwrap_unchecked() };
				black_box(alloc.allocate(black_box(layout)));
			});
		});
	}

	group.finish();
}

fn bench_random_deallocations(c: &mut Criterion) {
	let mut rng = rand::thread_rng();
	let mut group = c.benchmark_group("bench_random_deallocations");
	group.sampling_mode(criterion::SamplingMode::Flat);

	for alloc in [
		&Global.named("Global"),
		&Arena::<_, Global>::try_with_capacity(ExponentialGrowth, GIB)
			.unwrap()
			.named("ArenaAllocator<Global, Default, 1GiB>"),
		&StackAllocator::<Global>::new(GIB)
			.unwrap()
			.named("StackAllocator<Global, Default, 1GiB>"),
		&PoolAllocator::<_, Global>::try_with_capacity(
			MAX_BLOCK_LAYOUT,
			ExponentialGrowth,
			Bytes::MiB(16).as_bytes() / MAX_BLOCK_LAYOUT.size(),
		)
		.unwrap()
		.named("PoolAllocator<Global, Default, (32, 8) Blocks, 16MiB>"),
	] as [&dyn NamedAllocator; _]
	{
		group.bench_function(format!("{}", alloc), |b| {
			b.iter_custom(|iters| {
				let mut ptrs = Vec::with_capacity(iters as usize);

				let start = Instant::now();

				for _ in 0..iters {
					let layout = unsafe { *LAYOUTS.choose(&mut rng).unwrap_unchecked() };

					ptrs.push((
						black_box(alloc.allocate(black_box(layout))), //
						black_box(layout),
					));
				}

				for (ptr, layout) in ptrs.into_iter().rev() {
					let Ok(ptr) = ptr else { continue };

					black_box(unsafe { alloc.deallocate(black_box(ptr.cast()), black_box(layout)) });
				}

				start.elapsed()
			});
		});
	}

	group.finish();
}

enum MaybeResettable<'a> {
	Resettable(Box<dyn NamedResettableAllocator + 'a>),
	NonResettable(Box<dyn NamedAllocator + 'a>),
}

impl<'a> MaybeResettable<'a> {
	pub fn resettable<A: NamedAllocator + Resettable + 'a>(alloc: A) -> Self { Self::Resettable(Box::new(alloc)) }

	pub fn non_resettable<A: NamedAllocator + 'a>(alloc: A) -> Self { Self::NonResettable(Box::new(alloc)) }
}

impl MaybeResettable<'_> {
	pub fn inner(&self) -> &dyn NamedAllocator {
		match self {
			Self::Resettable(alloc) => alloc.as_ref(),
			Self::NonResettable(alloc) => alloc.as_ref(),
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

impl Deref for MaybeResettable<'static> {
	type Target = dyn NamedAllocator;

	fn deref(&self) -> &Self::Target {
		match self {
			Self::Resettable(alloc) => alloc.as_ref(),
			Self::NonResettable(alloc) => alloc.as_ref(),
		}
	}
}
