// https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Core/FApp

#[path = "E:/projects/saga/crates/alloc/benches/ecs.rs"]
pub mod ecs;
#[path = "E:/projects/saga/crates/alloc/benches/mc.rs"]
pub mod mc;

use std::{
	alloc::Layout,
	fmt::Debug,
	hint::black_box,
	num::NonZero,
	ops::{Deref, DerefMut, Mul},
	ptr::NonNull,
	rc::Rc,
	time::{Duration, Instant},
};

use glam::{Quat, UVec2, Vec3, Vec4};
use rand::Rng;

use saga_alloc::{
	AllocError,
	Allocator,
	Resettable,
	allocator::{
		Arena,
		DEFAULT_CPU_BLOCK_SIZE,
		DEFAULT_GPU_BLOCK_SIZE,
		Global,
		ResetHint,
		TaggedFrameAllocator,
		TaggedFrameAllocatorDescriptor,
		TaggedFrameHeap,
		policies::ExponentialGrowth,
		stack::double_ended::{OwnedBottom, OwnedTop},
	},
	boxed::Box,
	cast_dyn,
	collections::{CommandBucket, FixedVec, Vec},
	delegate_resettable,
};
use saga_core::{delegate_allocate, mem::Bytes};
use log::{debug, info, trace};

use ecs::{
	App,
	ComponentId,
	Entity,
	Resource,
	component::{Bundle, Component},
};
use input::InputAction;
use particle::{EmitterBehavior, ParticleConfig, ParticleEmitter, ParticleEmitterConfig, ParticleSystem};

pub struct Inventory<A: Allocator> {
	pub items: Vec<Item, A>,
}

pub struct MoveAction;
impl InputAction for MoveAction {
	type Output = Vec3;
}

pub struct AttackAction;
impl InputAction for AttackAction {
	type Output = bool;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayerAction {
	Move { direction: Vec3 },
	Attack { target: Entity },
	Collect { item: Entity },
}
impl Component for PlayerAction {}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct WorldTime {
	pub start_time: Instant,
	pub time: Time,
	pub last_frame_time: Instant,
}
impl Resource for WorldTime {}

impl WorldTime {
	pub const fn dt(&self) -> f32 { self.time.delta }
}

// region: Components

// https://docs.unity3d.com/6000.2/Documentation/ScriptReference/Time.html
// https://docs.unity3d.com/Packages/com.unity.entities@1.0/api/Unity.Entities.SystemAPI.Time.html
#[derive(Debug, Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Time {
	pub delta: f32,
	#[doc(alias = "elapsed")]
	pub total: f64,
}
impl Component for Time {}

pub struct SpawnPoint {
	pub position: Vec3,
	pub direction: Vec3,
}
impl Component for SpawnPoint {}

// region: Transform

// https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/transforms-concepts.html
// https://docs.unity3d.com/Packages/com.unity.entities@1.4/api/Unity.Transforms.LocalTransform.html
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
	pub position: Vec3,
	pub rotation: Quat,
	pub scale: Vec3,
}
impl Component for Transform {}

impl Transform {
	/// Get the unit vector in the local `X` direction.
	#[inline]
	pub fn local_x(&self) -> Vec3 { self.rotation * Vec3::X }

	#[inline]
	pub fn right(&self) -> Vec3 { self.local_x() }

	#[inline]
	pub fn left(&self) -> Vec3 { -self.local_x() }

	/// Get the unit vector in the local `Y` direction.
	#[inline]
	pub fn local_y(&self) -> Vec3 { self.rotation * Vec3::Y }

	#[inline]
	pub fn up(&self) -> Vec3 { self.local_y() }

	#[inline]
	pub fn down(&self) -> Vec3 { -self.local_y() }

	/// Get the unit vector in the local `Z` direction.
	#[inline]
	pub fn local_z(&self) -> Vec3 { self.rotation * Vec3::Z }

	#[inline]
	pub fn forward(&self) -> Vec3 { -self.local_z() }

	#[inline]
	pub fn back(&self) -> Vec3 { self.local_z() }
}

impl Default for Transform {
	fn default() -> Self {
		Self {
			position: Vec3::ZERO,
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		}
	}
}

// endregion

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Velocity(pub Vec3);
impl Component for Velocity {}

impl Deref for Velocity {
	type Target = Vec3;

	fn deref(&self) -> &Self::Target { &self.0 }
}

impl DerefMut for Velocity {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Color {
	pub r: u8,
	pub g: u8,
	pub b: u8,
	pub a: u8,
}
impl Component for Color {}

impl Color {
	const BLACK: Self = Self {
		r: 0,
		g: 0,
		b: 0,
		a: 255,
	};
	const WHITE: Self = Self {
		r: 255,
		g: 255,
		b: 255,
		a: 255,
	};

	/// Linearly interpolates between two colors.
	/// `t` is the interpolation factor, clamped between 0.0 and 1.0.
	pub fn lerp(self, end: Color, t: f32) -> Self {
		let t = t.clamp(0.0, 1.0);

		// 1. Convert u8 colors to normalized f32 Vec4s for calculation.
		let start = Vec4::new(
			self.r as f32 / 255.0,
			self.g as f32 / 255.0,
			self.b as f32 / 255.0,
			self.a as f32 / 255.0,
		);

		// 2. Use glam's optimized lerp function. This will likely use SIMD.
		let color = start.lerp(
			Vec4::new(
				end.r as f32 / 255.0,
				end.g as f32 / 255.0,
				end.b as f32 / 255.0,
				end.a as f32 / 255.0,
			),
			t,
		) * 255.0;

		// 3. Convert the result back to u8 Color.
		Color {
			r: color.x as u8,
			g: color.y as u8,
			b: color.z as u8,
			a: color.w as u8,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Health {
	pub health: f32,
}

impl Health {
	pub const FULL: Self = Self { health: 100.0 };

	pub const fn new(health: f32) -> Self { Self { health } }

	pub const fn is_alive(&self) -> bool { self.health > 0.0 }
}

impl Component for Health {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidBody {
	pub velocity: Vec3,
	pub acceleration: Vec3,
}
impl Component for RigidBody {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Player {
	pub index: u8,
}
impl Component for Player {}

// endregion

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerBundle {
	pub player: Player,
	pub health: Health,
	pub transform: Transform,
	pub rigidbody: RigidBody,
	pub score: Score,
}

impl Bundle for PlayerBundle {
	fn components(ids: &mut impl FnMut(ComponentId)) {
		ids(Player::type_id());
		ids(Health::type_id());
		ids(Transform::type_id());
		ids(RigidBody::type_id());
		ids(Score::type_id());
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Score(pub u32);
impl Component for Score {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ItemType {
	Weapon,
	HealthPack,
	Armor,
	Potion,
	Shield,
	Score,
	Misc,
}
impl Component for ItemType {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item;
impl Component for Item {}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemBundle {
	pub item: Item,
	pub transform: Transform,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Enemy;
impl Component for Enemy {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemySpawner {
	pub timer: f32,
}
impl Component for EnemySpawner {}
impl Resource for EnemySpawner {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alive;
impl Component for Alive {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dead;
impl Component for Dead {}

pub struct LevelLoader<A: Allocator + 'static> {
	grid_size: UVec2,
	persistent_allocator: OwnedTop<A>,
	temporary_allocator: OwnedBottom<A>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
	pub world_size: Vec3,
	pub gravity: Vec3,
	pub time_step: f32,
}
impl Component for Config {}
impl Resource for Config {}

pub trait DebugAllocator: Allocator + Debug {}
impl<A: Allocator + Debug> DebugAllocator for A {}

type Allocators<'a> = Vec<Box<dyn DebugAllocator + 'a, Rc<Arena<ExponentialGrowth, &'a (dyn Allocator + 'a)>>>>;

#[derive(Debug)]
pub struct GameWorld<'a> {
	pub allocators: Allocators<'a>,
	pub config: Config,
}

impl GameWorld<'_> {
	pub fn rng() -> rand::rngs::ThreadRng { rand::rng() }
}

impl Default for GameWorld<'_> {
	fn default() -> Self {
		Self {
			allocators: Vec::new(),
			config: Config {
				world_size: Vec3::new(100.0, 100.0, 100.0),
				gravity: Vec3::new(0.0, -9.81, 0.0),
				time_step: 1.0 / 60.0,
			},
		}
	}
}

pub enum Angle {
	Degrees(f32),
	Radians(f32),
}

pub fn run(world: &mut GameWorld, duration: Duration) -> (Duration, Duration, ecs::Time) {
	let config = world.config;
	assert!(
		world.allocators.len() >= 3,
		"GameWorld.allocators must provide player, item, and particle allocators",
	);

	info!("Creating Tagged Heap and Allocators");

	// region: tagged allocators
	let mut gpu_arena =
		TaggedFrameHeap::new(unsafe { Layout::from_size_align_unchecked(DEFAULT_GPU_BLOCK_SIZE, align_of::<u8>()) });

	let mut cpu_arena =
		TaggedFrameHeap::new(unsafe { Layout::from_size_align_unchecked(DEFAULT_CPU_BLOCK_SIZE, align_of::<u8>()) });

	let mut game_single_frame_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "GameSingleFrame",
		valid_frames: 1,
		arena: &cpu_arena,
	});

	let mut game_double_frame_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "GameDoubleFrame",
		valid_frames: 2,
		arena: &cpu_arena,
	});

	let mut game_to_render_thread_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "GameToRenderThread",
		valid_frames: 3,
		arena: &cpu_arena,
	});

	let mut render_to_gpu_to_game_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "RenderToGPUToGame",
		valid_frames: 6,
		arena: &cpu_arena,
	});

	let mut render_single_frame_cpu_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "RenderSingleFrameCPU",
		valid_frames: 2,
		arena: &cpu_arena,
	});

	let mut thread_memory_scratch_pad_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "ThreadMemoryScratchPad",
		valid_frames: 1,
		arena: &cpu_arena,
	});

	// GPU allocator used for transferring data from game to GPU

	let mut game_to_gpu_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "GameToGPU",
		valid_frames: 5,
		arena: &gpu_arena,
	});

	let mut render_single_frame_gpu_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "RenderSingleFrameGPU",
		valid_frames: 2,
		arena: &gpu_arena,
	});

	let mut particle_double_frame_gpu_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "ParticleDoubleFrameGPU",
		valid_frames: 2,
		arena: &gpu_arena,
	});

	let mut physics_single_frame_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
		name: "PhysicsSingleFrame",
		valid_frames: 1,
		arena: &cpu_arena,
	});

	// endregion: tagged allocators

	info!("Crating resources");

	let mut app = App::new();
	app.insert_resource(config);
	app.insert_resource(TmpAllocator::owned(ThreadLocal::new(|| {
		Arena::with_capacity(ExponentialGrowth, Bytes::MiB(1).as_bytes())
	})));

	info!("Registering systems and layers");

	let input_layer = app.create_layer().unwrap();
	let simulation_layer = app.create_layer().unwrap();
	let rendering_layer = app.create_layer().unwrap();

	// --- Simulate Input Phase ---
	// simulate_player_input(&state, &mut action_list);
	app.register_system(input_layer, PlayerActionSimulationSystem);

	// Update player (placeholder)
	// state.player.position.x += 0.1 * delta_time.as_secs_f32();

	// Update enemies
	// update_enemies(&mut state, delta_time.as_secs_f32());

	// Handle interactions (killing enemies, collecting items)
	// handle_interactions(&mut state);

	// Update particle systems and emitters
	// update_particles(&mut state, delta_time);
	app.register_system(simulation_layer, PlayerUpdateSystem);
	app.register_system(simulation_layer, AiUpdateSystem);
	app.register_system(simulation_layer, EnemySpawnerSystem::new());

	// All particle system updates

	// update_spawning_base(
	// 	&mut state.base_particle_system,
	// 	&mut state.active_base_emitters,
	// 	delta_time,
	// );
	// state.physics_updater.update(&mut state.base_particle_system, dt);
	// Add other updaters for base system if needed

	// Update billboard particles
	// update_spawning_billboard(
	// 	&mut state.billboard_particle_system,
	// 	&mut state.active_billboard_emitters,
	// 	delta_time,
	// );

	// Update order matters: non-physics first to sync kills
	// state.rotation_updater.update(&mut state.billboard_particle_system, dt);
	// state.color_updater.update(&mut state.billboard_particle_system, dt);
	app.register_system(input_layer, particle::ColorUpdateSystem);

	// Physics runs last to do the swap_remove for all base components
	// state.physics_updater.update(&mut state.billboard_particle_system.base, dt);

	// Remove dead emitters
	// state.active_base_emitters.retain(|e| !e.lifetime.is_zero());
	// state.active_billboard_emitters.retain(|e| !e.lifetime.is_zero());
	app.register_system(input_layer, particle::ParticleLifeUpdateSystem);

	info!("Spawning player entity");

	let player = app
		.spawn()
		.add(Player { index: 0 })
		.add(Health { health: 100.0 })
		.add(Transform {
			position: Vec3::ZERO,
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		})
		.add(Velocity(Vec3::ZERO))
		.add(RigidBody {
			velocity: Vec3::ZERO,
			acceleration: Vec3::ZERO,
		})
		.id();

	// app.run_systems(base_layer);

	info!("Setting up game entities and simulation");

	let player_alloc = world.allocators[0].as_ref();
	let item_alloc = world.allocators[1].as_ref();
	let particle_system_alloc = world.allocators[2].as_ref();

	// Create particle system using the passed allocator
	let mut particles = ParticleSystem::new_in(particle_system_alloc);
	info!("Particle system created");

	// Initialize particle emitters for realistic workload
	let mut emitters = Vec::<ParticleEmitter, _>::new();
	let mut rng = GameWorld::rng();

	// Spawn multiple particle emitters at various positions for realistic particle load
	for i in 0..10 {
		let position = Vec3::new(rng.random_range(-20.0..20.0), 0.5, rng.random_range(-20.0..20.0));
		emitters.push(particle::effects::fountain(position));
	}
	info!("Spawned {} particle emitters", emitters.len());

	info!("--- Starting Game Simulation ---");
	// Could create a frame arena here if needed for temporary allocations
	// let mut frame_arena_buffer = [0u8; ARENA_SIZE];
	// let frame_arena = ArenaAllocator::new(&mut frame_arena_buffer);

	let start_time = Instant::now();
	app.insert_resource(WorldTime {
		start_time,
		time: Time { delta: 0.0, total: 0.0 },
		last_frame_time: start_time,
	});
	let mut last_frame_time = start_time;
	let target_frame_time = Duration::from_secs_f32(1.0 / 60.0); // Target 60 FPS

	let (mut min, mut max) = (Duration::MAX, Duration::ZERO);
	let mut no_pacing_frame_time = ecs::Time::default();

	while Instant::now().duration_since(start_time) < duration {
		trace!("New frame started");

		{
			app.resource_mut::<TmpAllocator>()
				.expect("Failed to get TmpAllocator")
				.allocator_mut()
				.reset(ResetHint::RetainCapacity);

			trace!("Succefully resetted tmp allocator");
		}

		let now = Instant::now();
		let time = Time {
			delta: now.duration_since(last_frame_time).as_secs_f32(),
			total: now.duration_since(start_time).as_secs_f64(),
		};

		app.resource_mut::<WorldTime>().unwrap().time = time;
		app.resource_mut::<WorldTime>().unwrap().last_frame_time = now;

		// ====================================================================
		// Per-Frame Allocations using custom allocators
		// This is where the passed allocators are actually exercised
		// ====================================================================

		// 1. Spatial query simulation using player_alloc
		// Simulate collecting entities within detection radius (realistic game workload)
		// {
		// 	let mut nearby_entities = Vec::<(u32, Vec3), _>::new_in(player_alloc);
		// 	// Simulate finding ~10-50 nearby entities per frame
		// 	let nearby_count = (time.total * 10.0) as usize % 40 + 10;
		// 	for i in 0..nearby_count {
		// 		nearby_entities.push((
		// 			i as u32,
		// 			Vec3::new((i as f32 * 0.1).sin() * 10.0, 0.0, (i as f32 * 0.1).cos() * 10.0),
		// 		));
		// 	}
		// 	black_box(nearby_entities.len());
		// }

		// // 2. Collectible items processing using item_alloc
		// // Simulate per-frame item collection candidates
		// {
		// 	let mut collectible_items = Vec::<(u32, f32, Transform), _>::new_in(item_alloc);
		// 	let item_count = (time.total * 5.0) as usize % 30 + 5;
		// 	for i in 0..item_count {
		// 		collectible_items.push((
		// 			i as u32,
		// 			(i as f32).sqrt(),
		// 			Transform {
		// 				position: Vec3::new(i as f32, 0.0, i as f32 * 2.0),
		// 				rotation: Quat::IDENTITY,
		// 				scale: Vec3::ONE,
		// 			},
		// 		));
		// 	}
		// 	black_box(collectible_items.len());
		// }

		// // 3. Dead entity tracking for deferred cleanup
		// {
		// 	let mut dead_entities = Vec::<u32, _>::new_in(player_alloc);
		// 	// Simulate finding dead entities (varies per frame)
		// 	let dead_count = (time.total * 2.0) as usize % 10;
		// 	for i in 0..dead_count {
		// 		dead_entities.push(i as u32 + 1000);
		// 	}
		// 	black_box(dead_entities.len());
		// }

		// // 4. Update particle system using particle_system_alloc
		// particles.update(&time, &mut emitters);
		// black_box(particles.particle_count());

		// // 5. Build render command lists (simulated) using item_alloc
		// {
		// 	let mut render_commands = Vec::<(Transform, u32), _>::new_in(item_alloc);
		// 	// Simulate collecting transforms for rendering
		// 	let render_count = 50 + (time.total * 3.0) as usize % 100;
		// 	for i in 0..render_count {
		// 		render_commands.push((
		// 			Transform {
		// 				position: Vec3::new(i as f32 * 0.5, 0.0, i as f32 * 0.3),
		// 				rotation: Quat::from_rotation_y(i as f32 * 0.1),
		// 				scale: Vec3::ONE,
		// 			},
		// 			i as u32, // material_id
		// 		));
		// 	}
		// 	black_box(render_commands.len());
		// }

		// // 6. Physics broadphase simulation using player_alloc
		// {
		// 	let mut aabb_pairs = Vec::<(u32, u32), _>::new_in(player_alloc);
		// 	// Simulate potential collision pairs from broadphase
		// 	let pair_count = 20 + (time.total * 4.0) as usize % 80;
		// 	for i in 0..pair_count {
		// 		aabb_pairs.push((i as u32, (i + 1) as u32));
		// 	}
		// 	black_box(aabb_pairs.len());
		// }

		// ====================================================================
		// Run ECS systems
		// ====================================================================

		app.run_systems(
			input_layer,
			&ecs::Time {
				delta: time.delta,
				total: time.total,
			},
		);

		app.run_systems(
			simulation_layer,
			&ecs::Time {
				delta: time.delta,
				total: time.total,
			},
		);

		app.run_systems(
			rendering_layer,
			&ecs::Time {
				delta: time.delta,
				total: time.total,
			},
		);

		// Note: All per-frame allocations are automatically dropped at end of their scopes
		// This exercises the allocator's deallocation path each frame

		last_frame_time = now;

		// Simulate frame delay
		let elapsed = Instant::now().duration_since(now);

		min = min.min(elapsed);
		max = max.max(elapsed);
		no_pacing_frame_time.delta = elapsed.as_secs_f32();
		no_pacing_frame_time.total += elapsed.as_secs_f64();

		// calculate average frame time
		if elapsed < target_frame_time {
			std::thread::sleep(target_frame_time - elapsed);
		}
	}

	info!("--- Simulation Finished ---");

	(min, max, no_pacing_frame_time)
}

#[derive(Debug)]
struct ThreadLocal<A> {
	allocators: Box<[A]>,
}

unsafe impl<A: Send> Send for ThreadLocal<A> {}
unsafe impl<A: Send> Sync for ThreadLocal<A> {}

impl<A> ThreadLocal<A> {
	pub fn new(mut creator: impl FnMut() -> A) -> Self {
		let mut allocators = Box::new_uninit_slice_in(
			std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
			Global,
		);

		for allocator in allocators.iter_mut() {
			allocator.write(creator());
		}

		Self {
			allocators: unsafe { allocators.assume_init() },
		}
	}

	pub fn get(&self) -> &A
	where
		A: Send,
	{
		let thread_id =
			unsafe { core::mem::transmute::<std::thread::ThreadId, NonZero<u64>>(std::thread::current().id()) }.get()
				as usize;
		let index = thread_id % self.allocators.len();
		&self.allocators[index]
	}
}

impl<A> Drop for ThreadLocal<A> {
	fn drop(&mut self) {
		trace!(
			target: "ThreadLocalAllocator::drop",
			"Dropping ThreadLocal Allocator with {} allocators",
			self.allocators.len()
		);
	}
}

unsafe impl<A: Allocator + Send> Allocator for ThreadLocal<A> {
	delegate_allocate!(self.get());
}

impl<A: Resettable + Send> Resettable for ThreadLocal<A> {
	delegate_resettable!(self.get());
}

pub struct InputSystem;

impl<A: Allocator> ecs::System<A> for InputSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		// Placeholder: In a real system, this would process queued player inputs.
		// For each player entity, check for input actions and update components accordingly.
	}
}

pub struct PlayerActionSimulationSystem;

impl<A: Allocator> ecs::System<A> for PlayerActionSimulationSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		// action_list.clear(); // Clear actions from previous frame
		let kill_radius_sq = 1.0 * 1.0; // Player kills enemies within 1 unit
		let collect_radius_sq = 1.5 * 1.5; // Player collects items within 1.5 units

		let player_position = world.query::<(&Player, &Transform)>().single(world).1.position;

		// Check for enemies in range
		for (id, _, enemy_transform) in world.query::<(Entity, &Enemy, &Transform)>().iter(world) {
			let dist_sq = player_position.distance_squared(enemy_transform.position);
			if dist_sq < kill_radius_sq {
				// action_list.push(PlayerAction::Attack {
				// 	target_enemy_id: id,
				// });
			}
		}

		// Check for items in range
		for (id, _, item_transform) in world.query::<(Entity, &Item, &Transform)>().iter(world) {
			let dist_sq = player_position.distance_squared(item_transform.position);
			if dist_sq < collect_radius_sq {
				// action_list.push(PlayerAction::Collect {
				// 	target_item_id: id,
				// });
			}
		}
	}
}

pub struct PlayerActionSystem;

impl<A: Allocator> ecs::System<A> for PlayerActionSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		for action in world.query::<&PlayerAction>().iter(world) {
			match action {
				PlayerAction::Move { direction } => {
					// Handle movement
				},
				PlayerAction::Attack { target } => {
					// Handle attack
				},
				PlayerAction::Collect { item } => {
					// Handle item pickup
				},
			}
		}

		// Placeholder: In a real system, this would process queued player inputs.
		// For each player entity, check for input actions and update components accordingly.
	}
}

pub struct VelocitySystem;

impl<A: Allocator> ecs::System<A> for VelocitySystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		let dt = world.resource::<WorldTime>().unwrap().dt();

		for (transform, velocity) in world.query::<(&mut Transform, &Velocity)>().iter(world) {
			transform.position += velocity.mul(dt);
		}
	}
}

pub struct PlayerUpdateSystem;

impl<A: Allocator> ecs::System<A> for PlayerUpdateSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		let dt = world.resource::<WorldTime>().unwrap().dt();

		for (_player, transform, velocity) in world.query::<(&Player, &mut Transform, &mut Velocity)>().iter(world) {
			transform.position += velocity.mul(dt);
		}
	}
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct Ai;
impl Component for Ai {}

pub struct AiUpdateSystem;

impl<A: Allocator> ecs::System<A> for AiUpdateSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		let world_size = world.resource::<Config>().unwrap().world_size;

		for (_, transform, velocity) in world.query::<(&Ai, &mut Transform, &mut Velocity)>().iter(world) {
			// Simple boundary bounce
			if transform.position.x.abs() > world_size.x / 2.0 {
				velocity.x *= -1.0;
			}

			if transform.position.z.abs() > world_size.z / 2.0 {
				velocity.z *= -1.0;
			}
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemySpawnerSystem {
	spawn_timer: f32,
}

impl EnemySpawnerSystem {
	pub const fn new() -> Self { Self { spawn_timer: 0.0 } }

	fn spawn_enemy(world: &mut ecs::World, position: Vec3, velocity: Vec3) -> Entity {
		world
			.spawn()
			.add(Enemy)
			.add(Transform {
				position,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			})
			.add(Velocity(velocity))
			.add(Health::FULL)
			.id()
	}
}

impl<A: Allocator> ecs::System<A> for EnemySpawnerSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		let dt = world.resource::<WorldTime>().unwrap().dt();

		let mut rng = GameWorld::rng();
		let enemy_count = world.query::<&Enemy>().iter(world).count();
		// Spawn new enemies periodically
		self.spawn_timer += dt;
		if self.spawn_timer > 3.0 && enemy_count < 10 {
			// Cap at 10 enemies
			let pos = Vec3::new(rng.random_range(-10.0..10.0), 0.0, rng.random_range(-10.0..10.0));
			let vel = Vec3::new(rng.random_range(-1.0..1.0), 0.0, rng.random_range(-1.0..1.0)).normalize_or_zero()
				* rng.random_range(1.0..3.0);

			let id = Self::spawn_enemy(world, pos, vel);

			debug!(
				target: "EnemySpawnerSystem::run",
				"Spawned Enemy {} at {:.1}", id, pos
			);

			self.spawn_timer = 0.0;
		}
	}
}

pub struct ItemSpawnerSystem;

impl<A: Allocator> ecs::System<A> for ItemSpawnerSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		let mut rng = GameWorld::rng();
		let item_type = if rng.random_bool(0.5) { ItemType::Potion } else { ItemType::Score };
		let position = Vec3::new(rng.random_range(-20.0..20.0), 0.0, rng.random_range(-20.0..20.0));
		let item_entity = world
			.spawn()
			.add(Item)
			.add(item_type)
			.add(Transform {
				position,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			})
			.id();

		info!("Spawned Item {} at {:.1}", item_entity, position);
	}
}

pub struct RenderingSystem;

impl<A: Allocator> ecs::System<A> for RenderingSystem {
	type In = ();

	fn archetype_key(&self) -> &[ComponentId] { &[] }

	fn run(&mut self, world: &mut ecs::World) {
		// Placeholder: In a real system, this would handle rendering logic.
		// For each renderable entity, gather necessary data and issue draw calls.

		// Placeholder Rendering
		// info!(
		// 	"Rendering Time: {:.2}s | Player: {:.1} | Enemies: {} | Items: {} | Particles: {}/{} | Score: {}",
		// 	{
		// 		Instant::now()
		// 			.duration_since(world.resource::<WorldTime>().unwrap().start_time)
		// 			.as_secs_f32()
		// 	},
		// 	{ world.query::<&Transform>().single().position },
		// 	{ world.query::<&Enemy>().iter(world).count() },
		// 	{ world.query::<&Item>().iter(world).count() },
		// 	{ world.query::<&particle::Particle>().iter(world).count() },
		// 	{ world.query::<&particle::Particle>().iter(world).count() },
		// 	{ world.query::<&Score>().single() }
		// );
	}
}

enum TmpAllocatorFeatures {
	Owner,
	Queryable,
	Resettable,
}

trait ResettableAllocator: Allocator + Resettable {}
impl<A: Allocator + Resettable> ResettableAllocator for A {}
trait GameAllocator: Allocator + Debug + Resettable {
	fn as_resettable(&self) -> &dyn ResettableAllocator;
	fn as_resettable_mut(&mut self) -> &mut dyn ResettableAllocator;
}
impl<A: Allocator + Debug + Resettable> GameAllocator for A {
	fn as_resettable(&self) -> &dyn ResettableAllocator { self }
	fn as_resettable_mut(&mut self) -> &mut dyn ResettableAllocator { self }
}

pub enum TmpAllocatorInner<'a> {
	Owned(Box<dyn GameAllocator + Send + Sync + 'static>),
	Borrowed(&'a (dyn GameAllocator + Send + Sync + 'static)),
}

impl Debug for TmpAllocatorInner<'_> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Owned(alloc) => f.debug_tuple("Owned").field(alloc).finish(),
			Self::Borrowed(alloc) => f.debug_tuple("Borrowed").field(alloc).finish(),
		}
	}
}

#[derive(Debug)]
pub struct TmpAllocator {
	inner: TmpAllocatorInner<'static>,
}

impl TmpAllocator {
	pub fn owned<A: GameAllocator + Send + Sync + 'static>(allocator: A) -> Self {
		Self {
			inner: TmpAllocatorInner::Owned(cast_dyn!(Box::<dyn GameAllocator + Send + Sync>::new(allocator))),
		}
	}

	pub fn allocator(&self) -> &dyn ResettableAllocator {
		match &self.inner {
			TmpAllocatorInner::Owned(boxed) => boxed.as_resettable(),
			TmpAllocatorInner::Borrowed(borrowed) => borrowed.as_resettable(),
		}
	}

	pub fn allocator_mut(&mut self) -> &mut dyn ResettableAllocator {
		match &mut self.inner {
			TmpAllocatorInner::Owned(boxed) => boxed.as_resettable_mut(),
			TmpAllocatorInner::Borrowed(_) => panic!("Cannot get mutable reference to borrowed allocator"),
		}
	}

	pub fn into_inner<A>(self) -> TmpAllocatorInner<'static>
	where
		A: ResettableAllocator + Send + Sync + 'static,
	{
		self.inner
	}
}

impl Resource for TmpAllocator {}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe impl Allocator for TmpAllocator {
	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator().allocate(layout)
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator().allocate_zeroed(layout)
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		self.allocator().resize(ptr, layout, new_size)
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		self.allocator().resize_zeroed(ptr, layout, new_size)
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator().reallocate(ptr, old_layout, new_layout)
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator().reallocate_zeroed(ptr, old_layout, new_layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { self.allocator().deallocate(ptr, layout) }
}

mod player {
	// Player-related items, stats, abilities, etc.

	pub struct Stats {
		pub health: f32,
		pub stamina: f32,
		pub mana: f32,
		pub strength: u32,
		pub agility: u32,
		pub intelligence: u32,
	}

	pub struct Abilities {
		// List of player abilities, e.g., special moves, spells, etc.
	}

	pub struct Inventory {
		// Player inventory management.
	}

	pub struct Skills {
		// Player skill tree or progression.
	}

	pub struct Quests {
		// Player quests and objectives.
	}

	pub struct Achievements {
		// Player achievements and milestones.
	}

	pub struct Customization {
		// Player appearance customization options.
	}

	pub struct Progression {
		// Player level, experience points, etc.
	}

	pub struct Settings {
		// Player-specific settings and preferences.
	}

	pub struct SaveData {
		// Player save data structure.
	}

	pub struct Multiplayer {
		// Multiplayer-related player data.
	}

	pub struct Social {
		// Player friends, guilds, etc.
	}

	pub struct Economy {
		// Player in-game currency, trading, etc.
	}
}

mod input {
	use std::fmt::Debug;

	use glam::{Vec2, Vec3, Vec3Swizzles};

	pub struct Action<A: InputAction> {
		_marker: core::marker::PhantomData<A>,
	}

	pub trait InputAction: 'static {
		type Output: ActionOutput;
	}

	pub struct InputComposite {
		pub ty: InputCompositeType,
		pub size: usize,
	}

	pub enum InputCompositeType {
		OneD,
		TwoD,
		ThreeD,
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub enum ActionValue {
		Bool(bool),
		Axis1D(f32),
		Axis2D(Vec2),
		Axis3D(Vec3),
	}

	impl ActionValue {
		pub fn dimension(&self) -> InputCompositeType {
			match self {
				ActionValue::Bool(_) => InputCompositeType::OneD,
				ActionValue::Axis1D(_) => InputCompositeType::OneD,
				ActionValue::Axis2D(_) => InputCompositeType::TwoD,
				ActionValue::Axis3D(_) => InputCompositeType::ThreeD,
			}
		}

		pub fn as_bool(&self) -> bool {
			match *self {
				Self::Bool(value) => value,
				Self::Axis1D(value) => value != 0.0,
				Self::Axis2D(value) => value != Vec2::ZERO,
				Self::Axis3D(value) => value != Vec3::ZERO,
			}
		}

		pub fn as_axis1d(&self) -> f32 {
			match *self {
				Self::Bool(true) => 1.0,
				Self::Bool(false) => 0.0,
				Self::Axis1D(value) => value,
				Self::Axis2D(value) => value.x,
				Self::Axis3D(value) => value.x,
			}
		}

		pub fn as_axis2d(&self) -> Vec2 {
			match *self {
				Self::Bool(true) => Vec2::X,
				Self::Bool(false) => Vec2::ZERO,
				Self::Axis1D(value) => Vec2::X * value,
				Self::Axis2D(value) => value,
				Self::Axis3D(value) => value.xy(),
			}
		}

		pub fn as_axis3d(&self) -> Vec3 {
			match *self {
				Self::Bool(true) => Vec3::X,
				Self::Bool(false) => Vec3::ZERO,
				Self::Axis1D(value) => Vec3::X * value,
				Self::Axis2D(value) => value.extend(0.0),
				Self::Axis3D(value) => value,
			}
		}
	}

	impl From<bool> for ActionValue {
		fn from(value: bool) -> Self { ActionValue::Bool(value) }
	}
	impl From<ActionValue> for bool {
		fn from(value: ActionValue) -> Self { value.as_bool() }
	}

	impl From<f32> for ActionValue {
		fn from(value: f32) -> Self { ActionValue::Axis1D(value) }
	}
	impl From<ActionValue> for f32 {
		fn from(value: ActionValue) -> Self { value.as_axis1d() }
	}

	impl From<Vec2> for ActionValue {
		fn from(value: Vec2) -> Self { ActionValue::Axis2D(value) }
	}
	impl From<ActionValue> for Vec2 {
		fn from(value: ActionValue) -> Self { value.as_axis2d() }
	}

	impl From<Vec3> for ActionValue {
		fn from(value: Vec3) -> Self { ActionValue::Axis3D(value) }
	}
	impl From<ActionValue> for Vec3 {
		fn from(value: ActionValue) -> Self { value.as_axis3d() }
	}

	pub enum State {}

	pub trait ActionOutput: From<ActionValue> + Default + Send + Sync + Debug + Clone + Copy + PartialEq {
		// const DIM: ActionValueDim;
	}

	impl ActionOutput for bool {}
	impl ActionOutput for f32 {}
	impl ActionOutput for Vec2 {}
	impl ActionOutput for Vec3 {}
}

mod items {
	macro_rules! items {
		($(
			$(#[$meta:meta])*
			$name:ident
		),* $(,)?) => {
			$(
				#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
				pub struct $name;
			)*
		};
	}

	pub enum Duration {
		SingleUse,
		MultiUse(u32),  // number of uses
		Temporary(f32), // duration in seconds
		Infinite,
	}

	pub struct ItemDescriptor {
		pub name: &'static str,
		pub value: u32,
		pub duration: Duration,
	}

	pub mod equipment {
		// Weapons, Armor, Shields, etc.

		pub mod weapons {
			// Swords, Guns, Bows, etc.
			items! {
				MeleeWeapon,
				RangedWeapon,
				Sword,
				Bow,
				Gun,
				Staff,
				Axe,
				Grenade
			}

			pub mod ammo {
				// Ammo types
				items! {
					Bullets,
					Arrows,
					MagicCharges
				}
			}
		}

		pub mod armor {
			// Helmets, Chestplates, etc.
			items! {
				Heavy,
				Medium,
				Light
			}
		}

		pub mod shields {
			// Defensive items.
		}
	}

	pub mod consumables {
		// Health Packs, Potions, etc.
		pub mod health_packs {
			// First aid kits, medkits, etc.
		}

		pub mod potions {
			pub struct Descriptor {
				pub value: f32,
				pub duration: f32,
			}

			// Health, Mana, Stamina potions.
			items! {
				Health,
				Mana,
				Stamina
			}
		}
	}

	pub mod craftables {
		// Materials used for crafting.
	}

	pub mod misc {
		// Score items, collectibles, etc.
	}
}

mod particle {
	// https://en.wikipedia.org/wiki/Particle_system
	// https://docs.kanzi.com/particles/1.0.0-beta1/working/particle-emitters.html
	// https://tgjp.github.io/Cheetah3D_jp/Cheetah3Dmanual/Objects/ParticleObjects/Particle-Emitter/ParticleEmitter.html
	// https://medium.com/@dkw5877/fun-with-particle-emitters-dcc438c4639f
	// https://learnopengl.com/In-Practice/2D-Game/Particles
	// https://developer.valvesoftware.com/wiki/Particle_System_Overview
	// https://realtimecollisiondetection.net/blog/?p=91

	// https://wiki.gdevelop.io/gdevelop5/extensions/particle-emitter3d/
	// https://wiki.gdevelop.io/gdevelop5/objects/particles_emitter/

	// https://manual.gamemaker.io/lts/en/Drag_And_Drop/Drag_And_Drop_Reference/Particles/Particle_Actions.htm
	// https://manual.gamemaker.io/beta/en/GameMaker_Language/GML_Reference/Drawing/Particles/Particle_Emitters/Particle_Emitters.htm

	// https://docs.godotengine.org/en/stable/tutorials/3d/particles/

	// https://dev.epicgames.com/documentation/en-us/unreal-engine/overview-of-niagara-effects-for-unreal-engine

	// https://antoinefougea.com/posts/unity-ecs-exploration-making-a-particle-system-part-1/
	// https://docs.unity3d.com/6000.2/Documentation/Manual/varying-particle-system-properties-over-time.html
	// https://docs.unity3d.com/6000.2/Documentation/Manual/PartSysRendererModule.html
	// https://docs.unity3d.com/6000.2/Documentation/Manual/particle-emissions-emitters.html
	// https://docs.unity3d.com/6000.2/Documentation/Manual/PartSysEmissionModule.html
	// https://docs.unity3d.com/6000.2/Documentation/Manual/PartSysUsage.html

	// https://create.roblox.com/docs/effects/particle-emitters#create-particle-emitters
	// https://create.roblox.com/docs/reference/engine/classes/ParticleEmitter#EmissionDirection
	// https://create.roblox.com/docs/reference/engine/datatypes/NumberRange
	// https://create.roblox.com/docs/reference/engine/datatypes/ColorSequence
	// https://create.roblox.com/docs/reference/engine/datatypes/NumberSequence

	use saga_core::f32;
	use std::{
		collections::btree_map::RangeMut,
		num::NonZero,
		ops::{Deref, DerefMut, Range, RangeInclusive, SubAssign},
		time::Duration,
	};

	use glam::{Quat, Vec2, Vec3};
	use rand::{Rng, distr::uniform};
	use saga_alloc::{Allocator, collections::Vec};

	use super::{Color, GameWorld, Time, Transform, Velocity, WorldTime, ecs};
	use ecs::{Component, ComponentId, Entity};

	/// A more complex particle system composed of the base system plus rotation data.
	pub struct BillboardParticleSystem<A: Allocator> {
		pub base: ParticleSystem<A>,
		pub rotations: Vec<f32, A>,          // in radians
		pub angular_velocities: Vec<f32, A>, // in radians per second
	}

	pub struct ParticleSystem<A: Allocator> {
		pub positions: Vec<Vec3, A>,
		pub velocities: Vec<Vec3, A>,
		pub initial_lifetimes: Vec<f32, A>,
		pub lifetimes: Vec<f32, A>,
		pub start_end_colors: Vec<Range<Color>, A>,
		pub current_colors: Vec<Color, A>,
	}

	impl<A: Allocator> ParticleSystem<A> {
		pub fn new_in(alloc: A) -> Self
		where
			A: Clone,
		{
			Self {
				positions: Vec::new_in(alloc.clone()),
				velocities: Vec::new_in(alloc.clone()),
				initial_lifetimes: Vec::new_in(alloc.clone()),
				lifetimes: Vec::new_in(alloc.clone()),
				start_end_colors: Vec::new_in(alloc.clone()),
				current_colors: Vec::new_in(alloc.clone()),
			}
		}

		pub const fn particle_count(&self) -> usize { self.positions.len() }

		pub fn update(&mut self, time: &Time, emitters: &mut [ParticleEmitter]) {
			// ParticleSpawnSystem: Spawn new particles from emitters.
			for emitter in emitters.iter_mut() {
				let EmitterState::Active {
					transform,
					lifetime,
					spawn_timer,
					behaviour,
				} = &mut emitter.state
				else {
					continue;
				};

				let spawn_limit = emitter.config.max_particles_per_frame.map_or(u32::MAX, NonZero::get);

				match behaviour {
					EmitterBehavior::Stream { rate } => {
						let particles_per_second = 1.0 / *rate as f64;
						*spawn_timer += time.delta as f64;

						let mut count = 0;
						while *spawn_timer >= particles_per_second && count < spawn_limit {
							self.spawn_particle(*transform, &emitter.config);
							*spawn_timer -= particles_per_second;
							count += 1;
						}
					},
					EmitterBehavior::Burst { remaining } => {
						*remaining = {
							let remaining = remaining.map_or(0, NonZero::get);
							let to_spawn = remaining.min(spawn_limit as usize);
							for _ in 0..to_spawn {
								self.spawn_particle(*transform, &emitter.config);
							}

							NonZero::new(remaining - to_spawn)
						};
					},
					EmitterBehavior::Pulse {
						count: spawn_count,
						interval,
					} => {
						let interval_secs = interval.as_secs_f64();

						let mut count = 0;
						while *spawn_timer >= interval_secs && count < spawn_limit {
							let num_to_spawn = (*spawn_count).min(spawn_limit - count);
							for _ in 0..num_to_spawn {
								self.spawn_particle(*transform, &emitter.config);
								count += 1;
							}
							*spawn_timer -= interval_secs;
						}
					},
				}

				*lifetime -= Duration::from_secs_f32(time.delta);
				if lifetime.is_zero() {
					emitter.state = EmitterState::Finished;
				}
			}

			// ParticleVelocitySystem: Update particle positions based on their velocities.
			for (position, &velocity) in self.positions.iter_mut().zip(self.velocities.iter()) {
				*position += velocity * time.delta;
			}
		}

		fn spawn_particle(&mut self, transform: Transform, config: &ParticleEmitterConfig) {
			let mut rng = GameWorld::rng();

			let local_pos = match config.shape {
				EmitterShape::Point => Vec3::ZERO,
				EmitterShape::Line(end_point) => end_point * rng.random::<f32>(),
				EmitterShape::Sphere { radius } => {
					// This is the corrected implementation for a random point in a sphere.
					let theta = rng.random_range(0.0..f32::consts::PI * 2.0);
					let phi = (1.0 - 2.0 * rng.random::<f32>()).acos();
					// Cube root distribution for uniform volume
					let r = radius * rng.random::<f32>().powf(1.0 / 3.0);

					Vec3::new(
						r * phi.sin() * theta.cos(), //
						r * phi.sin() * theta.sin(),
						r * phi.cos(),
					)
				},
				EmitterShape::Circle { radius, normal } => {
					let (axis_a, axis_b) = normal.any_orthonormal_pair();
					let (sin, cos) = rng.random_range(0.0..f32::consts::PI * 2.0).sin_cos();
					let r = radius * rng.random::<f32>().sqrt();
					axis_a * (cos * r) + axis_b * (sin * r)
				},
			};

			let speed = rng.random_range(config.particle.speed_range.clone());
			let (axis_a, axis_b) = config.particle.direction.any_orthonormal_pair();
			let angle = rng.random_range(0.0..f32::consts::PI * 2.0);
			let radius = rng.random_range(0.0..config.particle.direction_variance.sin());
			let disc_point = Vec3::new(angle.cos() * radius, angle.sin() * radius, 0.0);
			let cone_z = (1.0 - disc_point.x * disc_point.x - disc_point.y * disc_point.y).sqrt();
			let local_dir = axis_a * disc_point.x + axis_b * disc_point.y + config.particle.direction * cone_z;
			let final_dir = transform.rotation * local_dir.normalize_or_zero();
			let velocity = final_dir * speed;

			self.positions.push(transform.position + transform.rotation * local_pos);
			self.velocities.push(velocity);
			// self.velocities.push(config.particle.speed * transform.forward());
			self.lifetimes
				.push(rng.random_range(config.particle.lifetime_range.clone()).as_secs_f32().max(0.0)); // + rng.gen_range(-self.config.lifetime_variance..=self.config.lifetime_variance),
			self.current_colors.push(config.particle.color.start);
		}
	}

	type StartColor = Color;
	type EndColor = Color;

	#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
	pub struct InitialLifetime(pub f32);
	impl ecs::Component for InitialLifetime {}

	type AngularVelocity = f32;

	type BaseParticleComponents = (Transform, Velocity, InitialLifetime, LifeTime);
	type BillboardParticle = (BaseParticleComponents, StartColor, EndColor, Color, AngularVelocity);

	#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
	pub struct LifeTime(f32);
	impl ecs::Component for LifeTime {}
	impl LifeTime {
		pub const fn is_dead(&self) -> bool { self.0 <= 0.0 }
	}

	impl Deref for LifeTime {
		type Target = f32;

		fn deref(&self) -> &Self::Target { &self.0 }
	}

	impl DerefMut for LifeTime {
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
	}

	pub struct ParticleSpawnSystem;

	impl ParticleSpawnSystem {
		fn spawn_particle(&mut self, world: &mut ecs::World, transform: Transform, config: &ParticleEmitterConfig) {
			let mut rng = GameWorld::rng();

			let local_pos = match config.shape {
				EmitterShape::Point => Vec3::ZERO,
				EmitterShape::Line(end_point) => end_point * rng.random::<f32>(),
				EmitterShape::Sphere { radius } => {
					// This is the corrected implementation for a random point in a sphere.
					let theta = rng.random_range(0.0..f32::consts::PI * 2.0);
					let phi = (1.0 - 2.0 * rng.random::<f32>()).acos();
					// Cube root distribution for uniform volume
					let r = radius * rng.random::<f32>().powf(1.0 / 3.0);

					Vec3::new(
						r * phi.sin() * theta.cos(), //
						r * phi.sin() * theta.sin(),
						r * phi.cos(),
					)
				},
				EmitterShape::Circle { radius, normal } => {
					let (axis_a, axis_b) = normal.any_orthonormal_pair();
					let (sin, cos) = rng.random_range(0.0..f32::consts::PI * 2.0).sin_cos();
					let r = radius * rng.random::<f32>().sqrt();
					axis_a * (cos * r) + axis_b * (sin * r)
				},
			};

			let speed = rng.random_range(config.particle.speed_range.clone());
			let (axis_a, axis_b) = config.particle.direction.any_orthonormal_pair();
			let angle = rng.random_range(0.0..f32::consts::PI * 2.0);
			let radius = rng.random_range(0.0..config.particle.direction_variance.sin());
			let disc_point = Vec3::new(angle.cos() * radius, angle.sin() * radius, 0.0);
			let cone_z = (1.0 - disc_point.x * disc_point.x - disc_point.y * disc_point.y).sqrt();
			let local_dir = axis_a * disc_point.x + axis_b * disc_point.y + config.particle.direction * cone_z;
			let final_dir = transform.rotation * local_dir.normalize_or_zero();
			let velocity = final_dir * speed;

			world
				.spawn()
				.add(Transform {
					position: transform.position + transform.rotation * local_pos,
					rotation: Quat::IDENTITY,
					scale: Vec3::ONE,
				})
				.add(Velocity(velocity))
				.add(InitialLifetime(
					rng.random_range(config.particle.lifetime_range.clone()).as_secs_f32().max(0.0),
				))
				.add(LifeTime(
					rng.random_range(config.particle.lifetime_range.clone()).as_secs_f32().max(0.0),
				))
				.add(Range {
					start: config.particle.color.start,
					end: config.particle.color.end,
				});

			// self.positions.push(transform.position + transform.rotation * local_pos);
			// self.velocities.push(velocity);
			// // self.velocities.push(config.particle.speed * transform.forward());
			// self.lifetimes
			// 	.push(rng.random_range(config.particle.lifetime_range.clone()).as_secs_f32().max(0.0)); // + rng.gen_range(-self.config.lifetime_variance..=self.config.lifetime_variance),
			// self.current_colors.push(config.particle.color.start);
		}
	}

	impl<A: Allocator + Send + 'static> ecs::system::System<A> for ParticleSpawnSystem {
		type In = ();

		fn archetype_key(&self) -> &[ComponentId] { &[] }

		fn run(&mut self, world: &mut ecs::World) {
			let dt = world.resource::<WorldTime>().unwrap().dt();
			let tmp_allocator = world.resource::<super::TmpAllocator>().unwrap();
			let mut particles_to_spawn = Vec::<(Transform, ParticleEmitterConfig), _>::new_in(&*tmp_allocator);

			for emitter in world.query::<&mut ParticleEmitter>().iter(world) {
				let EmitterState::Active {
					transform,
					lifetime,
					spawn_timer,
					behaviour,
				} = &mut emitter.state
				else {
					continue;
				};

				let spawn_limit = emitter.config.max_particles_per_frame.map_or(u32::MAX, NonZero::get);

				match behaviour {
					EmitterBehavior::Stream { rate } => {
						let particles_per_second = 1.0 / *rate as f64;
						*spawn_timer += dt as f64;

						let mut count = 0;
						while *spawn_timer >= particles_per_second && count < spawn_limit {
							particles_to_spawn.push((*transform, emitter.config.clone()));
							// self.spawn_particle(world, *transform, &emitter.config);
							*spawn_timer -= particles_per_second;
							count += 1;
						}
					},
					EmitterBehavior::Burst { remaining } => {
						*remaining = {
							let remaining = remaining.map_or(0, NonZero::get);
							let to_spawn = remaining.min(spawn_limit as usize);
							for _ in 0..to_spawn {
								particles_to_spawn.push((*transform, emitter.config.clone()));
								// self.spawn_particle(world, *transform, &emitter.config);
							}

							NonZero::new(remaining - to_spawn)
						};
					},
					EmitterBehavior::Pulse {
						count: spawn_count,
						interval,
					} => {
						let interval_secs = interval.as_secs_f64();

						let mut count = 0;
						while *spawn_timer >= interval_secs && count < spawn_limit {
							let num_to_spawn = (*spawn_count).min(spawn_limit - count);
							for _ in 0..num_to_spawn {
								particles_to_spawn.push((*transform, emitter.config.clone()));
								// self.spawn_particle(world, *transform, &emitter.config);
								count += 1;
							}
							*spawn_timer -= interval_secs;
						}
					},
				}

				*lifetime -= Duration::from_secs_f32(dt);
				if lifetime.is_zero() {
					emitter.state = EmitterState::Finished;
				}
			}

			for (transform, config) in particles_to_spawn.drain(..) {
				self.spawn_particle(world, transform, &config);
			}
		}
	}

	// ParticleLifeSystem: Update particles lifes (and kill old ones).
	pub struct ParticleLifeUpdateSystem;

	impl<A: Allocator + Send + 'static> ecs::system::System<A> for ParticleLifeUpdateSystem {
		type In = ();

		fn archetype_key(&self) -> &[ComponentId] { &[] }

		fn run(&mut self, world: &mut ecs::World) {
			let dt = world.resource::<WorldTime>().unwrap().dt();
			let tmp_allocator = world.resource::<super::TmpAllocator>().unwrap();

			let mut dead_particles = Vec::<Entity, _>::new_in(tmp_allocator.allocator());
			for (entity, lifetime) in world.query::<(Entity, &mut LifeTime)>().iter(world) {
				lifetime.sub_assign(dt);
				if lifetime.is_dead() {
					dead_particles.push(entity);
				}
			}

			for particle in dead_particles {
				world.despawn(particle);
			}
		}
	}

	impl ParticleLifeUpdateSystem {
		pub fn update<A: Allocator>(&self, system: &mut ParticleSystem<A>, time: &Time) {
			let mut i = 0;
			while i < system.particle_count() {
				system.lifetimes[i] -= time.delta;

				match system.lifetimes[i] <= 0.0 {
					true => {
						// Perform a swap_remove by swapping with the last element and then popping.
						// This is an efficient O(1) removal.
						system.positions.swap_remove(i);
						system.velocities.swap_remove(i);
						system.initial_lifetimes.swap_remove(i);
						system.lifetimes.swap_remove(i);
						system.start_end_colors.swap_remove(i);
						system.current_colors.swap_remove(i);
					},
					false => i += 1,
				}
			}
		}
	}

	pub struct ColorUpdateSystem;

	impl<A: Allocator + Send + 'static> ecs::system::System<A> for ColorUpdateSystem {
		type In = ();

		fn archetype_key(&self) -> &[ComponentId] { &[] }

		fn run(&mut self, world: &mut ecs::World) {
			for (initial_lifetime, lifetime, color_range, color) in world
				.query::<(&InitialLifetime, &LifeTime, &Range<Color>, &mut Color)>()
				.iter(world)
			{
				let t = 1.0 - (lifetime.0 / initial_lifetime.0);
				*color = Color::lerp(color_range.start, color_range.end, t);
			}
		}
	}

	impl ColorUpdateSystem {
		pub fn update<A: Allocator>(&self, system: &mut ParticleSystem<A>) {
			for i in 0..system.particle_count() {
				let t = 1.0 - (system.lifetimes[i] / system.initial_lifetimes[i]);
				let color_range = &system.start_end_colors[i];
				system.current_colors[i] = Color::lerp(color_range.start, color_range.end, t);
			}
		}
	}

	#[derive(Debug, Clone, PartialEq)]
	pub struct ParticleEmitterDesc {
		pub config: ParticleEmitterConfig,
		pub transform: Transform,
		pub lifetime: Duration,
		pub behavior: EmitterBehavior,
	}

	// https://docs.kanzi.com/particles/1.0.0-beta1/working/particle-emitters.html
	// https://docs.phaser.io/api-documentation/namespace/gameobjects-particles
	// https://docs.phaser.io/api-documentation/class/gameobjects-particles-particleemitter
	// https://docs.phaser.io/api-documentation/class/gameobjects-particles-particle
	// https://docs.phaser.io/api-documentation/class/gameobjects-particles-emitterop
	#[derive(Debug, Clone, PartialEq)]
	pub struct ParticleEmitter {
		config: ParticleEmitterConfig,
		state: EmitterState,
	}
	impl Component for ParticleEmitter {}

	impl ParticleEmitter {
		pub fn new(desc: ParticleEmitterDesc) -> Self {
			Self {
				config: desc.config,
				state: EmitterState::Active {
					transform: desc.transform,
					lifetime: desc.lifetime,
					behaviour: desc.behavior,
					spawn_timer: 0.0,
				},
			}
		}

		pub fn is_active(&self) -> bool { matches!(self.state, EmitterState::Active { .. }) }
	}

	#[derive(Debug, Clone, PartialEq)]
	pub struct ParticleEmitterConfig {
		pub material_id: u32,
		pub mesh_id: u32,

		pub shape: EmitterShape,
		pub particle: ParticleConfig,

		/// A cap on particles spawned per frame to prevent hitches on large delta_time.
		pub max_particles_per_frame: Option<NonZero<u32>>,
	}

	impl ParticleEmitterConfig {
		pub fn new(
			material_id: u32,
			mesh_id: u32,
			max_particles_per_frame: Option<NonZero<u32>>,
			shape: EmitterShape,
			particle_desc: ParticleConfig,
		) -> Self {
			Self {
				material_id,
				mesh_id,
				shape,
				max_particles_per_frame,
				particle: particle_desc,
			}
		}
	}

	/// Defines the shape from which particles are emitted.
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub enum EmitterShape {
		Point,
		Line(Vec3), // A line from the emitter's origin to this point.
		Circle { radius: f32, normal: Vec3 },
		Sphere { radius: f32 },
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	enum EmitterState {
		Active {
			transform: Transform,
			spawn_timer: f64,
			lifetime: Duration,
			behaviour: EmitterBehavior,
		},
		Finished,
	}

	/// Defines the spawning behavior of an emitter.
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub enum EmitterBehavior {
		/// Spawns a continuous stream of particles.
		Stream {
			/// Number of particles to spawn per second.
			rate: f32,
		},
		/// Spawns a burst of particles at a regular interval.
		Pulse {
			/// Number of particles
			count: u32,
			/// Time between pulses.
			interval: Duration,
		},
		/// Spawns a single, instantaneous burst of particles.
		Burst { remaining: Option<NonZero<usize>> },
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq)]
	pub struct Particle {
		pub transform: Transform,
		pub velocity: Vec3,
		pub life: f32,
	}

	#[derive(Debug, Clone, PartialEq)]
	pub struct ParticleConfig {
		pub direction: Vec3,
		pub direction_variance: f32,
		pub color: Range<Color>,
		pub speed_range: Range<f32>,
		pub lifetime_range: Range<Duration>,
		// pub size: f32,
	}

	pub struct BillboardEmitterConfig {
		pub initial_rotation_range: Range<f32>, // in radians
		pub angular_velocity_range: Range<f32>, // in radians per second
	}

	pub struct BillboardParticleEmitter {
		pub emitter: ParticleEmitter,
		pub config: BillboardEmitterConfig,
	}

	impl BillboardParticleEmitter {
		pub fn new(base: ParticleEmitterDesc, desc: BillboardEmitterConfig) -> Self {
			Self {
				emitter: ParticleEmitter::new(base),
				config: desc,
			}
		}
	}

	// #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	// pub struct Range<T> {
	// 	pub start: T,
	// 	pub end: T,
	// }

	// impl<T: uniform::SampleUniform + PartialOrd> uniform::SampleRange<T> for Range<T> {
	// 	#[inline]
	// 	fn sample_single<R: rand::RngCore + ?Sized>(self, rng: &mut R) -> Result<T, uniform::Error> {
	// 		use uniform::UniformSampler;
	// 		T::Sampler::sample_single(self.start, self.end, rng)
	// 	}

	// 	#[inline]
	// 	fn is_empty(&self) -> bool { !(self.start < self.end) }
	// }

	pub mod effects {
		//! A library of pre-configured particle effects, updated for the compositional emitter design.
		use saga_core::{num::NonZero, time::Duration};

		use glam::{Quat, Vec3};

		use super::{
			BillboardEmitterConfig,
			BillboardParticleEmitter,
			Color,
			EmitterBehavior,
			EmitterShape,
			ParticleConfig,
			ParticleEmitter,
			ParticleEmitterConfig,
			ParticleEmitterDesc,
			Range,
			Transform,
		};

		/// Creates a continuous 3D fountain effect.
		/// This is a `Base` effect, as the water droplets don't need individual rotation.
		pub fn fountain(position: Vec3) -> ParticleEmitter {
			ParticleEmitter::new(ParticleEmitterDesc {
				config: ParticleEmitterConfig {
					material_id: 0, // Use a simple transparent material for water droplets.
					mesh_id: 0,     // Use a simple sphere or quad mesh for water droplets.
					shape: EmitterShape::Circle {
						radius: 0.1,
						normal: Vec3::Y,
					},
					particle: ParticleConfig {
						direction: Vec3::Y,
						direction_variance: 15.0_f32.to_radians(),
						speed_range: 4.0..6.0,
						color: Range {
							start: Color {
								r: 100,
								g: 150,
								b: 255,
								a: 200,
							},
							end: Color {
								r: 100,
								g: 150,
								b: 255,
								a: 0,
							},
						},
						lifetime_range: Duration::from_secs_f32(2.0)..Duration::from_secs_f32(4.0),
					},
					max_particles_per_frame: NonZero::new(500),
				},
				transform: Transform {
					position,
					rotation: Quat::IDENTITY,
					scale: Vec3::ONE,
				},
				lifetime: Duration::MAX, // Emitter lives forever
				behavior: EmitterBehavior::Stream { rate: 200.0 },
			})
		}

		/// Creates a fiery 3D explosion effect.
		/// This is a `Billboard` effect, as the fiery debris should tumble.
		pub fn explosion(position: Vec3) -> BillboardParticleEmitter {
			BillboardParticleEmitter::new(
				ParticleEmitterDesc {
					config: ParticleEmitterConfig {
						mesh_id: 0,     // Use a simple quad mesh for explosion particles.
						material_id: 1, // Use a fiery material for explosion particles.
						particle: ParticleConfig {
							direction: Vec3::ZERO,                      // No preferred direction
							direction_variance: 180.0_f32.to_radians(), // Emit in a full sphere
							color: Range {
								start: Color {
									r: 255,
									g: 200,
									b: 50,
									a: 255,
								},
								end: Color {
									r: 200,
									g: 50,
									b: 0,
									a: 0,
								},
							},
							speed_range: 5.0..12.0,
							lifetime_range: Duration::from_secs_f32(0.4)..Duration::from_secs_f32(1.2),
						},
						shape: EmitterShape::Sphere { radius: 0.2 },
						max_particles_per_frame: None, // lifetime_range: Duration::from_secs_f32(0.4)..=Duration::from_secs_f32(1.2),
						                               // shape: EmitterShape::Sphere { radius: 0.2 },
						                               // local_direction: Vec3::ZERO,                // No preferred direction
						                               // direction_variance: 180.0_f32.to_radians(), // Emit in a full sphere
						                               // speed_range: 5.0..=12.0,
						                               // color_start: Color {
						                               // 	r: 255,
						                               // 	g: 200,
						                               // 	b: 50,
						                               // 	a: 255,
						                               // },
						                               // color_end: Color {
						                               // 	r: 200,
						                               // 	g: 50,
						                               // 	b: 0,
						                               // 	a: 0,
						                               // }
						                               // max_particles_per_frame: None,
					},
					transform: Transform {
						position,
						..Default::default()
					},
					lifetime: Duration::from_secs_f32(0.1), // Emitter only lasts for a moment
					behavior: EmitterBehavior::Burst {
						remaining: NonZero::new(500),
					},
				},
				BillboardEmitterConfig {
					initial_rotation_range: 0.0..(360.0_f32.to_radians()),
					angular_velocity_range: (-180.0_f32.to_radians())..(180.0_f32.to_radians()),
				},
			)
		}

		/// Creates a 3D smoke trail effect, which uses billboarded particles.
		pub fn rocket_trail(transform: Transform) -> BillboardParticleEmitter {
			BillboardParticleEmitter::new(
				ParticleEmitterDesc {
					config: ParticleEmitterConfig {
						material_id: 0, // Use a simple transparent material for smoke.
						mesh_id: 0,     // Use a simple quad mesh for smoke.
						particle: ParticleConfig {
							direction: -Vec3::Y, // Smoke goes "down" relative to the emitter
							direction_variance: 25.0_f32.to_radians(),
							speed_range: 0.3..0.7,
							color: Range {
								start: Color {
									r: 150,
									g: 150,
									b: 150,
									a: 200,
								},
								end: Color {
									r: 50,
									g: 50,
									b: 50,
									a: 0,
								},
							},
							lifetime_range: Duration::from_secs_f32(1.3)..Duration::from_secs_f32(2.7),
						},
						shape: EmitterShape::Sphere { radius: 0.2 },
						max_particles_per_frame: NonZero::new(100),
					},
					transform,
					lifetime: Duration::MAX, // Lives as long as the rocket does
					behavior: EmitterBehavior::Pulse {
						count: 20,
						interval: Duration::from_millis(100),
					},
				},
				BillboardEmitterConfig {
					initial_rotation_range: 0.0..(360.0_f32.to_radians()),
					angular_velocity_range: (-20.0_f32.to_radians())..(20.0_f32.to_radians()),
				},
			)
		}

		/// Creates a magical healing spell effect with spinning motes.
		pub fn healing_spell(position: Vec3) -> BillboardParticleEmitter {
			BillboardParticleEmitter::new(
				ParticleEmitterDesc {
					config: ParticleEmitterConfig {
						material_id: 0, // Use a simple transparent material for motes.
						mesh_id: 0,     // Use a simple quad mesh for motes.
						particle: ParticleConfig {
							direction: Vec3::Y,
							direction_variance: 10.0_f32.to_radians(),
							color: Range {
								start: Color {
									r: 100,
									g: 255,
									b: 100,
									a: 180,
								},
								end: Color {
									r: 200,
									g: 255,
									b: 200,
									a: 0,
								},
							},
							speed_range: 0.5..1.1,
							lifetime_range: Duration::from_secs_f32(2.0)..Duration::from_secs_f32(3.0),
						},
						shape: EmitterShape::Circle {
							radius: 0.8,
							normal: Vec3::Y,
						},
						max_particles_per_frame: NonZero::new(200),
					},
					transform: Transform {
						position,
						..Default::default()
					},
					lifetime: Duration::from_secs(5),
					behavior: EmitterBehavior::Stream { rate: 50.0 },
				},
				BillboardEmitterConfig {
					initial_rotation_range: 0.0..0.0,
					angular_velocity_range: (30.0_f32.to_radians())..(45.0_f32.to_radians()),
				},
			)
		}

		/// Creates a wide-area rain effect. Does not need rotation.
		pub fn rain(center_of_cloud: Vec3) -> ParticleEmitter {
			ParticleEmitter::new(ParticleEmitterDesc {
				config: ParticleEmitterConfig {
					material_id: 0, // Use a simple transparent material for raindrops.
					mesh_id: 0,     // Use a simple quad mesh for raindrops.
					particle: ParticleConfig {
						direction: -Vec3::Y,
						direction_variance: 2.0_f32.to_radians(),
						color: Range {
							start: Color {
								r: 180,
								g: 200,
								b: 255,
								a: 150,
							},
							end: Color {
								r: 200,
								g: 220,
								b: 255,
								a: 100,
							},
						},
						speed_range: 14.0..16.0,
						lifetime_range: Duration::from_secs_f32(0.8)..Duration::from_secs_f32(1.2),
					},
					shape: EmitterShape::Circle {
						radius: 10.0,
						normal: -Vec3::Y,
					},
					max_particles_per_frame: NonZero::new(1000),
				},
				transform: Transform {
					position: center_of_cloud,
					..Default::default()
				},
				lifetime: Duration::MAX,
				behavior: EmitterBehavior::Stream { rate: 400.0 },
			})
		}

		/// Creates a shower of welding sparks, which require rotation.
		pub fn welding_sparks(nozzle_transform: Transform) -> BillboardParticleEmitter {
			BillboardParticleEmitter::new(
				ParticleEmitterDesc {
					config: ParticleEmitterConfig {
						mesh_id: 0,     // Use a simple quad mesh for sparks.
						material_id: 2, // Use a bright, emissive material for sparks.
						shape: EmitterShape::Point,
						max_particles_per_frame: NonZero::new(200),
						particle: ParticleConfig {
							lifetime_range: Duration::from_secs_f32(0.3)..Duration::from_secs_f32(0.7),
							direction: Vec3::X,
							direction_variance: 15.0_f32.to_radians(),
							color: Range {
								start: Color {
									r: 255,
									g: 220,
									b: 180,
									a: 255,
								},
								end: Color {
									r: 255,
									g: 100,
									b: 0,
									a: 100,
								},
							},
							speed_range: 7.0..13.0,
						},
					},
					behavior: EmitterBehavior::Pulse {
						count: 15,
						interval: Duration::from_millis(50),
					},
					lifetime: Duration::MAX,
					transform: nozzle_transform,
				},
				BillboardEmitterConfig {
					initial_rotation_range: 0.0..(360.0_f32.to_radians()),
					angular_velocity_range: (-720.0_f32.to_radians())..(720.0_f32.to_radians()),
				},
			)
		}
	}
}

mod frustrum_culling {
	use std::ptr::NonNull;

	enum ObjectType {
		Mesh,
		Landscape,
		LodSelector,
	}

	struct Object {
		ty: ObjectType,    // uint type; mesh, landscape, lod-selector etc
		data: NonNull<()>, // pointer to object data
	}
}

type TextureHandle = u32;

pub struct Viewport {
	pub x: u32,
	pub y: u32,
	pub width: u32,
	pub height: u32,
}

pub struct RenderCommandBucketDesc<'a> {
	pub view: Viewport,
	pub view_matrix: glam::Mat4,
	pub projection_matrix: glam::Mat4,
	pub render_targets: &'a [TextureHandle],
}

pub struct RenderCommandBucket<K, A: Allocator> {
	view: Viewport,
	view_matrix: glam::Mat4,
	projection_matrix: glam::Mat4,
	render_targets: FixedVec<u32, 8>,
	commands: CommandBucket<K, ecs::World, (), A>,
}

impl<K, A: Allocator> RenderCommandBucket<K, A> {
	pub fn new_in(desc: RenderCommandBucketDesc, alloc: A) -> Self
	where
		A: Clone,
	{
		Self {
			view: desc.view,
			view_matrix: desc.view_matrix,
			projection_matrix: desc.projection_matrix,
			render_targets: FixedVec::from_slice(desc.render_targets).unwrap(),
			commands: CommandBucket::new_in(alloc.clone(), Arena::new_in(Default::default(), alloc)),
		}
	}

	pub fn submit(&mut self, world: &mut ecs::World) {
		// SetViewMatrix();
		// SetProjectionMatrix();
		// SetRenderTargets();

		// self.commands.submit(world, buffers);
	}
}
