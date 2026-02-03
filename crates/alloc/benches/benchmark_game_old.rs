use std::{
	alloc::Layout,
	any::Any,
	collections::HashMap,
	fmt,
	fmt::{Debug, Formatter},
	marker::PhantomData,
	ops::{Add, AddAssign, Mul, MulAssign, Sub, SubAssign},
	ptr,
	ptr::NonNull,
	time::Instant,
};

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use glam::{Mat4, Quat, UVec2, UVec3, Vec2, Vec3, Vec3A};
use rand::Rng;
use saga_alloc::{
	Allocator,
	allocator::{Arena, BorrowedBufferAllocator, FixedSizeAllocator, Global, fixed_policies},
	boxed::Box,
	collections::Vec,
};

const VERTICES: [Vec3; 36] = [
	Vec3::new(-0.5, -0.5, -0.5),
	Vec3::new(0.5, -0.5, -0.5),
	Vec3::new(0.5, 0.5, -0.5),
	Vec3::new(0.5, 0.5, -0.5),
	Vec3::new(-0.5, 0.5, -0.5),
	Vec3::new(-0.5, -0.5, -0.5),
	Vec3::new(-0.5, -0.5, 0.5),
	Vec3::new(0.5, -0.5, 0.5),
	Vec3::new(0.5, 0.5, 0.5),
	Vec3::new(0.5, 0.5, 0.5),
	Vec3::new(-0.5, 0.5, 0.5),
	Vec3::new(-0.5, -0.5, 0.5),
	Vec3::new(-0.5, 0.5, 0.5),
	Vec3::new(-0.5, 0.5, -0.5),
	Vec3::new(-0.5, -0.5, -0.5),
	Vec3::new(-0.5, -0.5, -0.5),
	Vec3::new(-0.5, -0.5, 0.5),
	Vec3::new(-0.5, 0.5, 0.5),
	Vec3::new(0.5, 0.5, 0.5),
	Vec3::new(0.5, 0.5, -0.5),
	Vec3::new(0.5, -0.5, -0.5),
	Vec3::new(0.5, -0.5, -0.5),
	Vec3::new(0.5, -0.5, 0.5),
	Vec3::new(0.5, 0.5, 0.5),
	Vec3::new(-0.5, -0.5, -0.5),
	Vec3::new(0.5, -0.5, -0.5),
	Vec3::new(0.5, -0.5, 0.5),
	Vec3::new(0.5, -0.5, 0.5),
	Vec3::new(-0.5, -0.5, 0.5),
	Vec3::new(-0.5, -0.5, -0.5),
	Vec3::new(-0.5, 0.5, -0.5),
	Vec3::new(0.5, 0.5, -0.5),
	Vec3::new(0.5, 0.5, 0.5),
	Vec3::new(0.5, 0.5, 0.5),
	Vec3::new(-0.5, 0.5, 0.5),
	Vec3::new(-0.5, 0.5, -0.5),
];

const NORMALS: [Vec3; 36] = [
	Vec3::new(0.0, 0.0, -1.0),
	Vec3::new(0.0, 0.0, -1.0),
	Vec3::new(0.0, 0.0, -1.0),
	Vec3::new(0.0, 0.0, -1.0),
	Vec3::new(0.0, 0.0, -1.0),
	Vec3::new(0.0, 0.0, -1.0),
	Vec3::new(0.0, 0.0, 1.0),
	Vec3::new(0.0, 0.0, 1.0),
	Vec3::new(0.0, 0.0, 1.0),
	Vec3::new(0.0, 0.0, 1.0),
	Vec3::new(0.0, 0.0, 1.0),
	Vec3::new(0.0, 0.0, 1.0),
	Vec3::new(-1.0, 0.0, 0.0),
	Vec3::new(-1.0, 0.0, 0.0),
	Vec3::new(-1.0, 0.0, 0.0),
	Vec3::new(-1.0, 0.0, 0.0),
	Vec3::new(-1.0, 0.0, 0.0),
	Vec3::new(-1.0, 0.0, 0.0),
	Vec3::new(1.0, 0.0, 0.0),
	Vec3::new(1.0, 0.0, 0.0),
	Vec3::new(1.0, 0.0, 0.0),
	Vec3::new(1.0, 0.0, 0.0),
	Vec3::new(1.0, 0.0, 0.0),
	Vec3::new(1.0, 0.0, 0.0),
	Vec3::new(0.0, -1.0, 0.0),
	Vec3::new(0.0, -1.0, 0.0),
	Vec3::new(0.0, -1.0, 0.0),
	Vec3::new(0.0, -1.0, 0.0),
	Vec3::new(0.0, -1.0, 0.0),
	Vec3::new(0.0, -1.0, 0.0),
	Vec3::new(0.0, 1.0, 0.0),
	Vec3::new(0.0, 1.0, 0.0),
	Vec3::new(0.0, 1.0, 0.0),
	Vec3::new(0.0, 1.0, 0.0),
	Vec3::new(0.0, 1.0, 0.0),
	Vec3::new(0.0, 1.0, 0.0),
];

fn criterion_benchmark(c: &mut Criterion) { c.bench_function("game_loop", |b| b.iter(|| black_box(game_loop()))); }

fn game_loop() -> Option<()> {
	use components::*;

	let mut world = ecs::World::new();

	world.component_manager.register_component::<Transform, _>(Global, Global);
	world.component_manager.register_component::<Health, _>(Global, Global);
	world.component_manager.register_component::<RigidBody, _>(Global, Global);
	world.component_manager.register_component::<Gravity, _>(Global, Global);
	world.component_manager.register_component::<Camera, _>(Global, Global);

	let camera = world.entity_manager.create_entity();
	world.component_manager.add_component(
		camera,
		Transform {
			translation: Vec3::new(0.0, 0.0, 500.0),
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		},
	);
	world.component_manager.add_component(
		camera,
		Camera {
			projection: Camera::make_projection(FieldOfView::Degrees(45.0), 0.1, 1000.0, Vec2::new(1920.0, 1080.0)),
		},
	);

	let mut dt = 0.032;
	while !world.entity_manager.entities.is_empty() {
		let now = Instant::now();

		physics_update(&mut world, dt);

		render_update(&mut world, camera);

		dt = now.elapsed().as_secs_f32();
	}

	Some(())
}

// fn physics_update(query: Query<(&mut RigidBody, &mut Transform, &Gravity)>, dt: f32) {
fn physics_update(world: &mut ecs::World, dt: f32) {
	use components::*;

	// let entities = world.entity_manager.entities.iter();

	for entity in world.entity_manager.entities() {
		let (velocity, force) = {
			let component_manager = world.component_manager();
			let velocity = component_manager.get_component::<RigidBody>(entity).unwrap().velocity;
			let force = component_manager.get_component::<Gravity>(entity).unwrap().force;
			(velocity, force)
		};

		let component_manager = &mut world.component_manager;
		component_manager.get_component_mut::<Transform>(entity).unwrap().translation += velocity * dt;
		component_manager.get_component_mut::<RigidBody>(entity).unwrap().velocity += force * dt;
	}
}

fn render_update(world: &mut ecs::World, camera: ecs::Entity) {
	use components::*;

	let camera_transform = world.component_manager.get_component::<Transform>(camera).unwrap();
	let Camera { projection } = world.component_manager.get_component::<Camera>(camera).unwrap();

	for entity in world.entities() {
		let component_manager = world.component_manager();
		let transform = component_manager.get_component::<Transform>(entity).unwrap();

		let mut view = Mat4::from_cols_array_2d(&[
			[1.0, 0.0, 0.0, -camera_transform.translation.x],
			[0.0, 1.0, 0.0, -camera_transform.translation.y],
			[0.0, 0.0, 1.0, -camera_transform.translation.z],
			[0.0, 0.0, 0.0, 1.0],
		]);

		// Mat4::look_at_rh(eye, center, up);

		let model = Mat4::from_scale_rotation_translation(
			transform.scale,
			Quat::from_rotation_y(transform.rotation.y),
			transform.translation,
		);

		let rot_x = Mat4::from_rotation_x(transform.rotation.x);
		let rot_y = Mat4::from_rotation_y(transform.rotation.y);
		let rot_z = Mat4::from_rotation_z(transform.rotation.z);

		let translate = Mat4::from_translation(transform.translation);

		let scale = Mat4::from_scale(transform.scale);

		let model = translate * scale * rot_y;
	}
}

macro_rules! impl_math_ops {
	($type:ty) => {
		impl Add<f32> for $type {
			type Output = Self;

			fn add(self, rhs: f32) -> Self::Output { Self(self.0.map(|v| v + rhs)) }
		}

		impl AddAssign<f32> for $type {
			fn add_assign(&mut self, rhs: f32) { self.0 = self.0.map(|v| v + rhs); }
		}

		impl Sub<f32> for $type {
			type Output = Self;

			fn sub(self, rhs: f32) -> Self::Output { Self(self.0.map(|v| v - rhs)) }
		}

		impl SubAssign<f32> for $type {
			fn sub_assign(&mut self, rhs: f32) { self.0 = self.0.map(|v| v - rhs); }
		}

		impl Mul<f32> for $type {
			type Output = Self;

			fn mul(self, rhs: f32) -> Self::Output { Self(self.0.map(|v| v * rhs)) }
		}

		impl MulAssign<f32> for $type {
			fn mul_assign(&mut self, rhs: f32) { self.0 = self.0.map(|v| v * rhs); }
		}
	};
}

mod animation {
	use glam::{Quat, Vec3};

	#[derive(Debug, Clone, Copy, PartialEq)]
	struct UnitFloatRLCompressor {
		bits: u32,
	}

	impl UnitFloatRLCompressor {
		pub const fn new(bits: u32) -> Self { Self { bits } }

		pub fn compress(self, value: f32) -> u32 {
			assert!((0.0..=1.0).contains(&value), "Value must be in the range [0, 1]");

			let intervals = 1 << self.bits;
			let scaled = value * (intervals - 1) as f32;
			let rounded = (scaled + 0.5) as u32;

			if rounded > intervals - 1 { intervals - 1 } else { rounded }
		}

		pub fn decompress(self, quantized: u32) -> f32 {
			let intervals = 1 << self.bits;
			let interval_size = 1.0 / (intervals - 1) as f32;
			quantized as f32 * interval_size
		}
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	struct FloatRLCompressor {
		compression: UnitFloatRLCompressor,
		min: f32,
		max: f32,
	}

	impl FloatRLCompressor {
		pub const fn new(bits: u32, min: f32, max: f32) -> Self {
			Self {
				compression: UnitFloatRLCompressor::new(bits),
				max,
				min,
			}
		}

		pub fn compress(self, value: f32) -> u32 {
			let Self { min, max, compression } = self;
			let unit_value = (value - min) / (max - min);
			compression.compress(unit_value)
		}

		pub fn decompress(self, quantized: u32) -> f32 {
			let Self { min, max, compression } = self;
			let unit_value = compression.decompress(quantized);
			min + unit_value * (max - min)
		}
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	struct RotationCompressor {
		compression: FloatRLCompressor,
	}

	impl RotationCompressor {
		#[inline(always)]
		pub const fn new() -> Self {
			Self {
				compression: FloatRLCompressor::new(16, -1.0, 1.0),
			}
		}

		#[inline(always)]
		pub fn compress(self, qx: f32) -> u16 { self.compression.compress(qx) as u16 }

		#[inline(always)]
		pub fn decompress(&self, qx: u16) -> f32 { self.compression.decompress(qx as u32) }
	}

	struct TranslationCompressor {
		compression: FloatRLCompressor,
	}

	impl TranslationCompressor {
		const MIN: f32 = -2.0;
		const MAX: f32 = 2.0;

		#[inline(always)]
		pub const fn new() -> Self {
			Self {
				compression: FloatRLCompressor::new(16, Self::MIN, Self::MAX),
			}
		}

		#[inline(always)]
		pub fn compress(self, qx: f32) -> u16 { self.compression.compress(qx.clamp(Self::MIN, Self::MAX)) as u16 }

		#[inline(always)]
		pub fn decompress(&self, qx: u16) -> f32 { self.compression.decompress(qx as u32) }
	}

	struct ChannelCompression {}

	struct Keyframe {
		time: f32,
		value: f32,
	}

	struct AnimationClip {
		duration: f32,
	}

	enum Loop {
		Once,
		Repeat(u32),
		Infinite,
	}

	struct AnimationClipPlayer {
		clip: AnimationClip,
		time: f32, // for  movies with fixed frame rate this can be an integer
		speed: f32,
		playback_rate: f32,
		loops: u32, // NOTE: maybe make this a component
	}

	struct MorphAnimationSystem {}

	struct SkinnedAnimationSystem {}

	struct JointPoseUniform {
		rotation: Quat,
		translation: Vec3,
		scale: f32,
	}

	struct JointPose {
		rotation: Quat,
		translation: Vec3,
		scale: Vec3,
	}
}

mod components {
	use crate::ecs::Entity;

	use super::ecs::{Component, ComponentId};

	use glam::{Mat4, Quat, UVec2, UVec3, Vec2, Vec3, Vec3A};

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct Transform {
		pub translation: Vec3,
		pub rotation: Quat,
		pub scale: Vec3,
	}

	impl Transform {
		pub const fn new(translation: Vec3, rotation: Quat, scale: Vec3) -> Self {
			Self {
				translation,
				rotation,
				scale,
			}
		}

		pub const fn from_translation(translation: Vec3) -> Self {
			Self {
				translation,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			}
		}

		pub const fn from_rotation(rotation: Quat) -> Self {
			Self {
				translation: Vec3::ZERO,
				rotation,
				scale: Vec3::ONE,
			}
		}

		pub const fn from_scale(scale: Vec3) -> Self {
			Self {
				translation: Vec3::ZERO,
				rotation: Quat::IDENTITY,
				scale,
			}
		}

		pub fn from_mat4(mat: Mat4) -> Self {
			let (translation, rotation, scale) = mat.to_scale_rotation_translation();
			Self {
				translation,
				rotation,
				scale,
			}
		}

		pub fn translate(&mut self, translation: Vec3) {
			self.translation = Vec3::from(Vec3A::from(self.translation) + Vec3A::from(translation));
		}

		pub fn to_mat4(&self) -> Mat4 {
			Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
		}
	}

	impl Default for Transform {
		fn default() -> Self {
			Self {
				translation: Vec3::ZERO,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			}
		}
	}

	impl Component for Transform {
		const ID: ComponentId = 0;
		const NAME: &'static str = "Transform";
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct Health {
		pub health: f32,
	}

	impl Component for Health {
		const ID: ComponentId = 1;
		const NAME: &'static str = "Health";
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct RigidBody {
		pub velocity: Vec3,
		pub acceleration: Vec3,
	}

	impl Component for RigidBody {
		const ID: ComponentId = 2;
		const NAME: &'static str = "Rigidbody";
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct Gravity {
		pub force: Vec3,
	}

	impl Component for Gravity {
		const ID: ComponentId = 3;
		const NAME: &'static str = "Gravity";
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct Camera {
		pub projection: Mat4,
	}

	impl Component for Camera {
		const ID: ComponentId = 4;
		const NAME: &'static str = "Camera";
	}

	impl Camera {
		#[inline]
		pub fn make_projection(fov: FieldOfView, near: f32, far: f32, view_size: Vec2) -> Mat4 {
			Mat4::perspective_rh_gl(fov.to_radians(), view_size.x / view_size.y, near, far)
		}
	}

	#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
	pub enum FieldOfView {
		Radians(f32),
		Degrees(f32),
	}

	impl FieldOfView {
		#[inline]
		fn to_radians(self) -> f32 {
			match self {
				Self::Radians(radians) => radians,
				Self::Degrees(degrees) => degrees.to_radians(),
			}
		}

		#[inline]
		fn to_degrees(self) -> f32 {
			match self {
				Self::Radians(radians) => radians.to_degrees(),
				Self::Degrees(degrees) => degrees,
			}
		}
	}

	pub struct Move {
		pub direction: Vec3,
		pub acceleration: Vec3,
		pub velocity: Vec3,
		pub location: Vec3,
		pub start_location: Vec3,
	}

	impl Component for Move {
		const ID: ComponentId = 5;
		const NAME: &'static str = "Move";
	}

	pub struct Boid {
		pub heading: Vec3,
		pub avoidance: Vec3,
		pub center: Vec3,
		pub nearby_boids: u32,
	}

	pub struct Owner {
		pub entity: Entity, // UE4 uses TWeakObjectPtr<AActor> Owner;
	}
}

mod ecs {
	use saga_alloc::{
		Allocator,
		allocator::{Arena, BorrowedBufferAllocator, FixedSizeAllocator, Global, fixed_policies},
		boxed::Box,
		collections::Vec,
	};

	use saga_core::{
		alloc::Layout,
		any::Any,
		fmt,
		fmt::{Debug, Formatter},
		marker::PhantomData,
		ops::{Add, AddAssign, Mul, MulAssign, Sub, SubAssign},
		ptr,
		ptr::NonNull,
	};

	use std::{collections::HashMap, time::Instant};

	pub struct World {
		pub entity_manager: EntityManager<Global>,
		pub component_manager: ComponentManager<Global>,
	}

	impl World {
		pub fn new() -> Self {
			Self {
				entity_manager: EntityManager::new_in(Global),
				component_manager: ComponentManager::<Global>::new(),
			}
		}

		pub fn entities(&self) -> EntityIterator<'_, Global> {
			EntityIterator {
				entities: &self.entity_manager.entities,
				index: 0,
			}
		}

		pub fn component_manager(&self) -> &ComponentManager<Global> { &self.component_manager }

		pub fn component_manager_mut(&mut self) -> &mut ComponentManager<Global> { &mut self.component_manager }
	}

	struct BlobVec<A: Allocator> {
		item_layout: Layout,
		data: Vec<u8, A>,
		// None if the underlying type doesn't need to be dropped
		drop: Option<unsafe fn(NonNull<u8>)>,
	}

	pub struct Column<A: Allocator = Global> {
		data: BlobVec<A>,
		// added_ticks: Vec<UnsafeCell<Tick>>,
		// changed_ticks: Vec<UnsafeCell<Tick>>,
	}

	impl Column {
		pub const fn new<T: Component>() -> Self { Self::new_in::<T>(Global) }
	}

	impl<A: Allocator> Column<A> {
		pub const fn new_in<T: Component>(alloc: A) -> Self {
			fn drop<T>(ptr: NonNull<u8>) { unsafe { ptr.cast::<T>().drop_in_place() } }

			Self {
				data: BlobVec {
					item_layout: Layout::new::<T>(),
					data: Vec::new_in(alloc),
					drop: match core::mem::needs_drop::<T>() {
						true => Some(drop::<T>),
						false => None,
					},
				},
			}
		}
	}

	pub struct Table {
		entities: Vec<Entity>,
		components: Vec<Vec<Column>>,
	}

	pub struct Archetype<A: Allocator> {
		entities: Vec<Entity, A>,
	}

	impl<A: Allocator> Archetype<A> {
		pub fn new_in(alloc: A) -> Self {
			Self {
				entities: Vec::new_in(alloc),
			}
		}

		pub fn add_entity(&mut self, entity: Entity) { self.entities.push(entity); }
	}

	pub struct ArchetypeManager<A: Allocator> {
		archetypes: Vec<Archetype<A>, A>,
	}

	pub trait ReadonlyQueryData: QueryData<ReadOnly = Self> {}

	impl ReadonlyQueryData for () {}
	impl<T> ReadonlyQueryData for &T where T: Component {}
	impl<T1, T2> ReadonlyQueryData for (T1, T2)
	where
		T1: ReadonlyQueryData,
		T2: ReadonlyQueryData,
	{
	}

	impl<T1, T2, T3> ReadonlyQueryData for (T1, T2, T3)
	where
		T1: ReadonlyQueryData,
		T2: ReadonlyQueryData,
		T3: ReadonlyQueryData,
	{
	}

	impl<T1, T2, T3, T4> ReadonlyQueryData for (T1, T2, T3, T4)
	where
		T1: ReadonlyQueryData,
		T2: ReadonlyQueryData,
		T3: ReadonlyQueryData,
		T4: ReadonlyQueryData,
	{
	}

	impl<T1, T2, T3, T4, T5> ReadonlyQueryData for (T1, T2, T3, T4, T5)
	where
		T1: ReadonlyQueryData,
		T2: ReadonlyQueryData,
		T3: ReadonlyQueryData,
		T4: ReadonlyQueryData,
		T5: ReadonlyQueryData,
	{
	}

	pub trait QueryData {
		type ReadOnly: ReadonlyQueryData;
	}

	impl QueryData for () {
		type ReadOnly = ();
	}

	impl<'a, T> QueryData for &'a T
	where
		T: Component,
	{
		type ReadOnly = &'a T;
	}

	impl<'a, T> QueryData for &'a mut T
	where
		T: Component,
	{
		type ReadOnly = &'a T;
	}

	impl<T1, T2> QueryData for (T1, T2)
	where
		T1: QueryData,
		T2: QueryData,
	{
		type ReadOnly = (T1::ReadOnly, T2::ReadOnly);
	}

	impl<T1, T2, T3> QueryData for (T1, T2, T3)
	where
		T1: QueryData,
		T2: QueryData,
		T3: QueryData,
	{
		type ReadOnly = (T1::ReadOnly, T2::ReadOnly, T3::ReadOnly);
	}

	impl<T1, T2, T3, T4> QueryData for (T1, T2, T3, T4)
	where
		T1: QueryData,
		T2: QueryData,
		T3: QueryData,
		T4: QueryData,
	{
		type ReadOnly = (T1::ReadOnly, T2::ReadOnly, T3::ReadOnly, T4::ReadOnly);
	}

	impl<T1, T2, T3, T4, T5> QueryData for (T1, T2, T3, T4, T5)
	where
		T1: QueryData,
		T2: QueryData,
		T3: QueryData,
		T4: QueryData,
		T5: QueryData,
	{
		type ReadOnly = (T1::ReadOnly, T2::ReadOnly, T3::ReadOnly, T4::ReadOnly, T5::ReadOnly);
	}

	// trait System {
	// 	type Query: QueryData;
	// }

	// struct SystemManager<A: Allocator> {
	// 	systems: Vec<Box<dyn System, A>, A>,
	// }

	pub struct EntityIterator<'a, A: Allocator> {
		entities: &'a Vec<Entity, A>,
		index: usize,
	}

	impl<A: Allocator> Iterator for EntityIterator<'_, A> {
		type Item = Entity;

		fn next(&mut self) -> Option<Self::Item> {
			if self.index < self.entities.len() {
				let entity = self.entities[self.index];
				self.index += 1;
				Some(entity)
			} else {
				None
			}
		}
	}

	// struct Query<'a, T> {
	// 	_marker: PhantomData<(&'a T)>,
	// }

	// impl<'a, T> IntoIterator for Query<'a, T> {
	// 	type Item = Entity;
	// 	type IntoIter = EntityIterator<'a>;

	// 	fn into_iter(self) -> Self::IntoIter {
	// 		EntityIterator {
	// 			entities: &self.entities,
	// 			index: 0,
	// 		}
	// 	}
	// }

	pub struct EntityManager<A: Allocator> {
		pub entities: Vec<Entity, A>,
		generation: u32,
	}

	impl<A: Allocator> EntityManager<A> {
		pub fn new_in(alloc: A) -> Self {
			Self {
				entities: Vec::new_in(alloc),
				generation: 0,
			}
		}
	}

	impl<A: Allocator> EntityManager<A> {
		pub fn entities(&self) -> EntityIterator<'_, A> {
			EntityIterator {
				entities: &self.entities,
				index: 0,
			}
		}

		pub fn create_entity(&mut self) -> Entity {
			let entity = Entity::new(self.generation, self.entities.len() as u32);
			self.entities.push(entity);
			entity
		}

		pub fn remove_entity(&mut self, entity: Entity) { self.entities.retain(|e| *e != entity); }
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct Entity {
		id: u32,
		generation: u32,
		// position: Vec3,

		// Components
		// rigidbody: RigidBody,
		// transform: Transform,
		// health: Health,
	}

	impl Entity {
		pub fn new(id: u32, generation: u32) -> Self {
			Self {
				generation,
				id,
				// position: Vec3::ZERO,
				// rigidbody: RigidBody::default(),
				// transform: Transform::default(),
				// health: Health::default(),
			}
		}
	}

	trait ComponentArray {
		fn component_name(&self) -> &'static str;

		// fn insert(&mut self, entity: Entity, component: Component);
		fn remove(&mut self, entity: Entity);

		fn as_any(&self) -> &dyn Any;

		fn as_any_mut(&mut self) -> &mut dyn Any;
	}

	struct ComponentArrayImpl<A: Allocator, T> {
		components: Vec<(Entity, T), A>,
		// components: Vec<u8, A>,
		// component_layout: Layout,
		// entity_to_component: HashMap<usize, usize>,
	}

	impl<A: Allocator, T> ComponentArrayImpl<A, T> {
		pub fn get(&self, entity: Entity) -> Option<&T> {
			self.components.iter().find(|(e, _)| *e == entity).map(|(_, c)| c)
		}

		pub fn get_mut(&mut self, entity: Entity) -> Option<&mut T> {
			self.components.iter_mut().find(|(e, _)| *e == entity).map(|(_, c)| c)
		}

		pub fn insert(&mut self, entity: Entity, component: T) { self.components.push((entity, component)); }
	}

	impl<A: Allocator, T: Component> ComponentArrayImpl<A, T> {
		const COMPONENT_NAME: &'static str = T::NAME;
	}

	impl<A: Allocator + 'static, T: Component + 'static> ComponentArray for ComponentArrayImpl<A, T> {
		fn component_name(&self) -> &'static str { Self::COMPONENT_NAME }

		fn remove(&mut self, entity: Entity) {
			// std::vec::Vec::swap_remove(&mut self, index)

			self.components.retain(|(e, _)| *e != entity);
			// let component_index = self.entity_to_component.get(&entity.id).unwrap();
			// self.components.remove(*component_index);
		}

		fn as_any(&self) -> &dyn Any { self }

		fn as_any_mut(&mut self) -> &mut dyn Any { self }
	}

	impl<A: Allocator + Debug, T: Component + Debug> Debug for ComponentArrayImpl<A, T> {
		fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
			f.debug_struct(&format!("ComponentArray<{}>", T::name()))
				.field("components", &self.components)
				.finish()
		}
	}

	pub struct ComponentManager<A: Allocator, const MAX_COMPONENTS: usize = 64> {
		// components: [ComponentArrayImpl<A>; MAX_COMPONENTS],
		component_arrays: [Option<Box<dyn ComponentArray, A>>; MAX_COMPONENTS],
	}

	impl<A: Allocator, const MAX_COMPONENTS: usize> ComponentManager<A, MAX_COMPONENTS> {
		pub fn new() -> Self {
			Self {
				component_arrays: [const { None }; MAX_COMPONENTS],
			}
		}
	}

	impl<A: Allocator + Unpin, const MAX_COMPONENTS: usize> ComponentManager<A, MAX_COMPONENTS> {
		pub fn register_component<T: Component + 'static, ComponentsAllocator: Allocator + 'static>(
			&mut self,
			alloc: A,
			components_allocator: ComponentsAllocator,
		) {
			// self.components[T::ID as usize] = ComponentArrayImpl {
			// 	components: Vec::new_in(alloc),
			// 	component_layout: Layout::new::<T>(),
			// };

			if self.component_arrays[T::ID as usize].is_some() {
				return;
			}

			let array = Box::new_in(
				ComponentArrayImpl::<_, T> {
					components: Vec::new_in(components_allocator),
					// components: Vec::new_in(components_allocator),
					// component_layout: Layout::new::<T>(),
				},
				alloc,
			);

			let (ptr, alloc) = Box::into_raw_with_allocator(array);
			let array = unsafe { Box::<dyn ComponentArray, A>::from_raw_in(ptr, alloc) };

			self.component_arrays[T::ID as usize] = Some(array);
		}
	}

	impl<A: Allocator + 'static, const MAX_COMPONENTS: usize> ComponentManager<A, MAX_COMPONENTS> {
		#[inline]
		pub fn get_component<T: Component + 'static>(&self, entity: Entity) -> Option<&T> {
			self.get_component_array::<T>().get(entity)
		}

		#[inline]
		pub fn get_component_mut<T: Component + 'static>(&mut self, entity: Entity) -> Option<&mut T> {
			self.get_mut_component_array::<T>().get_mut(entity)
		}

		#[inline]
		pub fn add_component<T: Component + 'static>(&mut self, entity: Entity, component: T) {
			// self.components[T::ID as usize].components.push(T::ID);
			self.get_mut_component_array::<T>().insert(entity, component);
		}

		#[inline]
		pub fn remove_component<T: Component + 'static>(&mut self, entity: Entity) {
			self.get_mut_component_array::<T>().remove(entity);
		}

		#[inline]
		pub fn remove_entity(&mut self, entity: Entity) {
			for component in self.component_arrays.iter_mut().flatten() {
				component.remove(entity);
			}
		}

		#[inline]
		fn get_component_array<T: Component + 'static>(&self) -> &ComponentArrayImpl<A, T> {
			let array = self.component_arrays[T::ID as usize].as_ref().unwrap().as_any();
			array.downcast_ref::<ComponentArrayImpl<A, T>>().unwrap()
		}

		#[inline]
		fn get_mut_component_array<T: Component + 'static>(&mut self) -> &mut ComponentArrayImpl<A, T> {
			let array = self.component_arrays[T::ID as usize].as_mut().unwrap().as_any_mut();
			array.downcast_mut::<ComponentArrayImpl<A, T>>().unwrap()
		}
	}

	impl<A: Allocator + Debug, const MAX_COMPONENTS: usize> Debug for ComponentManager<A, MAX_COMPONENTS> {
		fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
			f.debug_struct("ComponentManager")
				.field(
					"component_arrays",
					&self
						.component_arrays
						.iter()
						.flatten()
						.map(AsRef::as_ref)
						.map(|c| format!("ComponentArray<{}>", c.component_name()))
						.collect::<std::vec::Vec<_>>(),
				)
				.finish()
		}
	}

	pub type ComponentId = u32;

	pub trait Component {
		const ID: ComponentId;
		const NAME: &'static str;

		fn name() -> &'static str { std::any::type_name::<Self>() }
	}
}
