//! Luwu native classes and traits (rfcs/native-classes.md): classes and traits written in Rust that Luwu code uses like
//! its own. A native class's objects hold a Rust value inline, and a native trait's methods are Rust functions that every
//! implementing class shares, whether it's written in Luwu or Rust.

use std::any::TypeId;
use std::cell::{Cell, UnsafeCell};
use std::ffi::{CStr, CString};
use std::marker::PhantomData;
use std::mem::{align_of, size_of, MaybeUninit};
use std::ops::{Deref, DerefMut};
use std::os::raw::{c_int, c_void};
use std::ptr::NonNull;
use std::rc::Rc as XRc;

use crate::chunk::Language;
use crate::error::{Error, Result};
use crate::function::Function;
use crate::state::{Lua, RawLua};
use crate::traits::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti};
use crate::util::{check_stack, StackGuard};
use crate::value::Value;
use crate::MultiValue;
use crate::{Class, Object};

/// A Rust type that Luwu code uses as a class, registered with [`Lua::register_native_class`].
///
/// Each object of the class holds a `Self`, which [`Object::borrow_native`] and [`Object::borrow_native_mut`] reach.
/// `typeof` of an object is `NAMESPACE.NAME`, so it reads like the path the class is imported from: a `Duration` that
/// `@std/time` exports is `@std/time.Duration`.
///
/// ```ignore
/// struct Duration(f64);
///
/// impl NativeClass for Duration {
///     const NAMESPACE: &'static CStr = c"@std/time";
///     const NAME: &'static CStr = c"Duration";
///
///     fn register(class: &mut NativeClassBuilder<Self>) {
///         class.constructor(|_, seconds: f64| Ok(Duration(seconds)));
///         class.method("seconds", |_, this, ()| Ok(this.0));
///     }
/// }
/// ```
pub trait NativeClass: Sized + 'static {
    /// The namespace, a require-by-string path like `@std/time` or `zune.fs`
    const NAMESPACE: &'static CStr;
    /// The class name, an identifier
    const NAME: &'static CStr;

    /// Adds the class's members
    fn register(class: &mut NativeClassBuilder<Self>);
}

// The cell a native object's value lives in, inline in the object's native data. The VM zeroes it when it makes the
// object, which reads as an object whose constructor hasn't run.
#[repr(C)]
struct NativeCell<T> {
    constructed: Cell<bool>,
    // the number of shared borrows, or -1 while it's borrowed mutably
    borrows: Cell<isize>,
    value: UnsafeCell<MaybeUninit<T>>,
}

// Native data follows the object's members and a 16-byte header, so its alignment is 8
const NATIVE_DATA_ALIGNMENT: usize = 8;

unsafe extern "C" fn drop_native_cell<T>(state: *mut ffi::lua_State, data: *mut c_void) {
    let cell = &*(data as *const NativeCell<T>);
    if cell.constructed.get() {
        // A destructor runs during a sweep: Lua calls from it are refused (running_gc) and a panic can't unwind out of it
        let extra = crate::state::ExtraData::get(state);
        let prev_gc = (*extra).running_gc;
        (*extra).running_gc = true;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (*cell.value.get()).assume_init_drop()));
        (*extra).running_gc = prev_gc;
        cell.constructed.set(false);
    }
}

/// A shared borrow of the Rust value an object of a [`NativeClass`] holds
pub struct NativeRef<T: NativeClass> {
    cell: NonNull<NativeCell<T>>,
    // keeps the object, and so its native data, alive
    _object: Object,
    // keeps the Lua state open after every `Lua` is dropped. It is declared last so it drops after `_object`.
    _lua: XRc<RawLua>,
}

impl<T: NativeClass> Deref for NativeRef<T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { (*self.cell.as_ref().value.get()).assume_init_ref() }
    }
}

impl<T: NativeClass> Drop for NativeRef<T> {
    fn drop(&mut self) {
        let cell = unsafe { self.cell.as_ref() };
        cell.borrows.set(cell.borrows.get() - 1);
    }
}

/// A mutable borrow of the Rust value an object of a [`NativeClass`] holds
pub struct NativeRefMut<T: NativeClass> {
    cell: NonNull<NativeCell<T>>,
    _object: Object,
    // see NativeRef
    _lua: XRc<RawLua>,
}

impl<T: NativeClass> Deref for NativeRefMut<T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { (*self.cell.as_ref().value.get()).assume_init_ref() }
    }
}

impl<T: NativeClass> DerefMut for NativeRefMut<T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { (*self.cell.as_ref().value.get()).assume_init_mut() }
    }
}

impl<T: NativeClass> Drop for NativeRefMut<T> {
    fn drop(&mut self) {
        unsafe { self.cell.as_ref() }.borrows.set(0);
    }
}

// Whether the value at the top of `state`'s stack is an object of a class `register_native_class::<T>` made. The names
// are checked first, which rules out every other kind of value cheaply.
unsafe fn is_native_of<T: NativeClass>(lua: &RawLua, state: *mut ffi::lua_State) -> bool {
    if ffi::lua_isnativeobject(state, -1, T::NAMESPACE.as_ptr(), T::NAME.as_ptr()) == 0 {
        return false;
    }
    if ffi::lua_classof(state, -1) == 0 {
        return false;
    }
    let class = ffi::lua_topointer(state, -1) as usize;
    ffi::lua_pop(state, 1);
    (*lua.extra()).native_classes.get(&class) == Some(&TypeId::of::<T>())
}

fn class_label<T: NativeClass>() -> String {
    format!("{}.{}", T::NAMESPACE.to_string_lossy(), T::NAME.to_string_lossy())
}

impl Object {
    // The cell of an object of `T`, constructed or not. Any other object is an error: its memory may be smaller than
    // `NativeCell<T>` or not native at all.
    fn native_data<T: NativeClass>(&self) -> Result<NonNull<NativeCell<T>>> {
        let lua = self.0.lua.lock();
        let state = lua.state();
        let data = unsafe {
            let _sg = StackGuard::new(state);
            check_stack(state, 2)?;
            lua.push_ref_at(&self.0, state);

            if !is_native_of::<T>(&lua, state) {
                return Err(Error::runtime(format!("expected an object of {}", class_label::<T>())));
            }
            ffi::lua_tonativeobject(state, -1)
        };

        Ok(NonNull::new(data as *mut NativeCell<T>).expect("a native class's objects have native data"))
    }

    // The cell of a constructed object of `T`
    fn native_cell<T: NativeClass>(&self) -> Result<NonNull<NativeCell<T>>> {
        let cell = self.native_data::<T>()?;
        if !unsafe { cell.as_ref() }.constructed.get() {
            return Err(Error::runtime(format!("this {} wasn't made by its constructor", class_label::<T>())));
        }
        Ok(cell)
    }

    /// Borrows the Rust value this object of the native class `T` holds
    pub fn borrow_native<T: NativeClass>(&self) -> Result<NativeRef<T>> {
        let cell = self.native_cell::<T>()?;
        let borrows = &unsafe { cell.as_ref() }.borrows;
        if borrows.get() < 0 {
            return Err(Error::runtime(format!("this {} is already borrowed mutably", class_label::<T>())));
        }
        borrows.set(borrows.get() + 1);
        Ok(NativeRef {
            cell,
            _object: self.clone(),
            _lua: self.0.lua.lock().0,
        })
    }

    /// Borrows the Rust value this object of the native class `T` holds mutably
    pub fn borrow_native_mut<T: NativeClass>(&self) -> Result<NativeRefMut<T>> {
        let cell = self.native_cell::<T>()?;
        let borrows = &unsafe { cell.as_ref() }.borrows;
        if borrows.get() != 0 {
            return Err(Error::runtime(format!("this {} is already borrowed", class_label::<T>())));
        }
        borrows.set(-1);
        Ok(NativeRefMut {
            cell,
            _object: self.clone(),
            _lua: self.0.lua.lock().0,
        })
    }

    /// Whether this is an object of the native class `T`
    pub fn is_native<T: NativeClass>(&self) -> bool {
        let lua = self.0.lua.lock();
        let state = lua.state();
        unsafe {
            let _sg = StackGuard::new(state);
            if check_stack(state, 2).is_err() {
                return false;
            }
            lua.push_ref_at(&self.0, state);
            is_native_of::<T>(&lua, state)
        }
    }

    /// The object's version of the function `name` of `trait_`, which `obj:Trait:name()` calls
    pub fn qualified(&self, trait_: &Class, name: &str) -> Result<Function> {
        let name = CString::new(name).map_err(|_| Error::runtime("a member name can't contain a NUL"))?;
        let lua = self.0.lua.lock();
        let state = lua.state();
        unsafe {
            let _sg = StackGuard::new(state);
            check_stack(state, 3)?;
            lua.push_ref_at(&self.0, state);
            lua.push_ref_at(&trait_.0, state);
            protect_lua!(state, 2, 3, |state| ffi::lua_getqualified(state, -2, -1, name.as_ptr()))?;
            Function::from_specified_stack(-1, &lua, state)
        }
    }
}

// A member a builder has added, with its function when it has one
struct PendingMember {
    name: CString,
    flags: c_int,
    function: Option<Function>,
}

// What NativeClassBuilder and NativeTraitBuilder share: the members, the field defaults, and building the class
struct MemberList {
    members: Vec<PendingMember>,
    defaults: Vec<(CString, Value)>,
    error: Option<Error>,
}

impl MemberList {
    fn new() -> Self {
        MemberList {
            members: Vec::new(),
            defaults: Vec::new(),
            error: None,
        }
    }

    fn cstring(&mut self, name: &str) -> CString {
        CString::new(name).unwrap_or_else(|_| {
            self.error.get_or_insert_with(|| Error::runtime(format!("member name {name:?} contains a NUL")));
            CString::default()
        })
    }

    fn add(&mut self, name: &str, flags: c_int, function: Option<Result<Function>>) {
        let name = self.cstring(name);
        let function = match function {
            Some(Ok(function)) => Some(function),
            Some(Err(error)) => {
                self.error.get_or_insert(error);
                None
            }
            None => None,
        };
        self.members.push(PendingMember { name, flags, function });
    }

    // Compiles `source`, a Luwu chunk that returns a function, into the member `name`
    fn add_luwu(&mut self, lua: &Lua, name: &str, flags: c_int, source: &str) {
        let function = lua.load(source).set_language(Language::Luwu).set_name(format!("={name}")).eval::<Function>();
        self.add(name, flags, Some(function));
    }

    fn add_default(&mut self, lua: &Lua, name: &str, value: impl IntoLua) {
        let name = self.cstring(name);
        match value.into_lua(lua) {
            Ok(value) => self.defaults.push((name, value)),
            Err(error) => {
                self.error.get_or_insert(error);
            }
        }
    }

    // Builds the class or trait with `build`, which calls lua_newclass or lua_newtrait with the members, and pushes it
    fn build(
        self,
        lua: &Lua,
        build: impl FnOnce(*mut ffi::lua_State, *const ffi::lua_ClassMember, c_int),
    ) -> Result<Class> {
        if let Some(error) = self.error {
            return Err(error);
        }

        let members: Vec<ffi::lua_ClassMember> = self
            .members
            .iter()
            .map(|member| ffi::lua_ClassMember {
                name: member.name.as_ptr(),
                flags: member.flags,
            })
            .collect();
        let functions: Vec<&Function> = self.members.iter().filter_map(|member| member.function.as_ref()).collect();

        let raw = lua.lock();
        let state = raw.state();
        unsafe {
            let _sg = StackGuard::new(state);
            check_stack(state, functions.len() as c_int + 3)?;

            for function in &functions {
                raw.push_ref_at(&function.0, state);
            }
            let count = members.len() as c_int;
            let nfunctions = functions.len() as c_int;
            protect_lua!(state, nfunctions, 1, |state| build(state, members.as_ptr(), count))?;

            for (name, value) in &self.defaults {
                value.push_into_specified_stack(&raw, state)?;
                protect_lua!(state, 2, 1, |state| ffi::lua_setmemberdefault(state, -2, name.as_ptr()))?;
            }

            Class::from_specified_stack(-1, &raw, state)
        }
    }
}

fn into_cstring(text: &str, what: &str) -> Result<CString> {
    CString::new(text).map_err(|_| Error::runtime(format!("a {what} can't contain a NUL")))
}

/// Adds the members of a [`NativeClass`], as [`NativeClass::register`] receives it
pub struct NativeClassBuilder<T: NativeClass> {
    lua: Lua,
    list: MemberList,
    traits: Vec<Class>,
    qualified: Vec<(Class, CString, Result<Function>)>,
    _type: PhantomData<T>,
}

impl<T: NativeClass> NativeClassBuilder<T> {
    // A method's function: it borrows the receiver's value for the call
    fn method_function<A, R>(&self, method: impl Fn(&Lua, &T, A) -> Result<R> + 'static) -> Result<Function>
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.lua.create_function(move |lua, (this, args): (Object, MultiValue)| {
            let value = this.borrow_native::<T>()?;
            method(lua, &value, A::from_lua_multi(args, lua)?)
        })
    }

    /// Adds a field that Luwu code reads and writes, stored on the object like a Luwu class's
    pub fn field(&mut self, name: &str) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_FIELD, None);
        self
    }

    /// Adds a field only the class's methods read, from Luwu. Rust code reads it through [`Object::get`].
    pub fn private_field(&mut self, name: &str) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_PRIVATE, None);
        self
    }

    /// Adds a field Luwu code can't assign after construction
    pub fn const_field(&mut self, name: &str) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_CONST, None);
        self
    }

    /// Gives a field a default, which each new object starts with
    pub fn default(&mut self, name: &str, value: impl IntoLua) -> &mut Self {
        let lua = self.lua.clone();
        self.list.add_default(&lua, name, value);
        self
    }

    /// Sets how the class constructs: `Class(...)` in Luwu calls `constructor` with the arguments, and the object
    /// holds the value it returns
    pub fn constructor<A>(&mut self, constructor: impl Fn(&Lua, A) -> Result<T> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
    {
        let function = self.lua.create_function(move |lua, (this, args): (Object, MultiValue)| {
            let value = constructor(lua, A::from_lua_multi(args, lua)?)?;
            // `debug.info` can hand a script this function to call on any object
            let cell = unsafe { this.native_data::<T>()?.as_ref() };
            if cell.constructed.get() {
                return Err(Error::runtime(format!("this {} is already constructed", class_label::<T>())));
            }
            unsafe { (*cell.value.get()).write(value) };
            cell.constructed.set(true);
            Ok(())
        });
        self.list.add("__init", ffi::LUA_CLASSMEMBER_METHOD, Some(function));
        self
    }

    /// Adds a method, called as `obj:name(...)` with a shared borrow of the object's value
    pub fn method<A, R>(&mut self, name: &str, method: impl Fn(&Lua, &T, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.method_function(method);
        self.list.add(name, ffi::LUA_CLASSMEMBER_METHOD, Some(function));
        self
    }

    /// Adds a method, called as `obj:name(...)` with a mutable borrow of the object's value
    pub fn method_mut<A, R>(&mut self, name: &str, method: impl Fn(&Lua, &mut T, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.lua.create_function(move |lua, (this, args): (Object, MultiValue)| {
            let mut value = this.borrow_native_mut::<T>()?;
            method(lua, &mut value, A::from_lua_multi(args, lua)?)
        });
        self.list.add(name, ffi::LUA_CLASSMEMBER_METHOD, Some(function));
        self
    }

    /// Adds a static function, called as `Class.name(...)`
    pub fn function<A, R>(&mut self, name: &str, function: impl Fn(&Lua, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.lua.create_function(move |lua, args: A| function(lua, args));
        self.list.add(name, ffi::LUA_CLASSMEMBER_FUNCTION, Some(function));
        self
    }

    /// Adds a method whose function you already have, written in Luwu or Rust. A Luwu function is the class's own, so it
    /// reads private fields like a method in a class body. Give each class its own function: one function has one owner.
    pub fn method_from(&mut self, name: &str, function: Function) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_METHOD, Some(Ok(function)));
        self
    }

    /// Adds a method written in Luwu: `source` is a chunk that returns the function, `self` first. Like a method in a
    /// class body, it reads the class's private fields.
    ///
    /// ```ignore
    /// class.luwu_method("next", "return function(self) return self.count + 1 end");
    /// ```
    pub fn luwu_method(&mut self, name: &str, source: &str) -> &mut Self {
        self.list.add_luwu(&self.lua, name, ffi::LUA_CLASSMEMBER_METHOD, source);
        self
    }

    /// Adds a static function written in Luwu: `source` is a chunk that returns the function
    pub fn luwu_function(&mut self, name: &str, source: &str) -> &mut Self {
        self.list.add_luwu(&self.lua, name, ffi::LUA_CLASSMEMBER_FUNCTION, source);
        self
    }

    /// Adds a static function whose function you already have, written in Luwu or Rust
    pub fn function_from(&mut self, name: &str, function: Function) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_FUNCTION, Some(Ok(function)));
        self
    }

    /// Adds a metamethod of the objects, like `__tostring` or `__add`, with a shared borrow of the receiver's value
    pub fn meta_method<A, R>(&mut self, name: &str, method: impl Fn(&Lua, &T, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.method(name, method)
    }

    /// Makes the class implement `trait_`, a trait written in Luwu or Rust
    pub fn implements(&mut self, trait_: &Class) -> &mut Self {
        self.traits.push(trait_.clone());
        self
    }

    /// Gives the class its own version of the function `name` of `trait_`, which `obj:Trait:name()` calls
    pub fn qualified<A, R>(
        &mut self,
        trait_: &Class,
        name: &str,
        method: impl Fn(&Lua, &T, A) -> Result<R> + 'static,
    ) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = self.list.cstring(name);
        let function = self.method_function(method);
        self.qualified.push((trait_.clone(), name, function));
        self
    }
}

impl Lua {
    /// Builds the native class `T` and returns its class value, which Luwu code constructs and calls like any class
    pub fn register_native_class<T: NativeClass>(&self) -> Result<Class> {
        assert!(
            align_of::<NativeCell<T>>() <= NATIVE_DATA_ALIGNMENT,
            "a native class's value can't need an alignment above {NATIVE_DATA_ALIGNMENT}"
        );

        let mut builder = NativeClassBuilder::<T> {
            lua: self.clone(),
            list: MemberList::new(),
            traits: Vec::new(),
            qualified: Vec::new(),
            _type: PhantomData,
        };
        T::register(&mut builder);

        let NativeClassBuilder { list, traits, qualified, .. } = builder;
        let class = list.build(self, |state, members, count| unsafe {
            ffi::lua_newclass(state, T::NAMESPACE.as_ptr(), T::NAME.as_ptr(), members, count, size_of::<NativeCell<T>>());
            ffi::lua_setnativeobjectdtor(state, -1, Some(drop_native_cell::<T>));
        })?;

        let raw = self.lock();
        let state = raw.state();
        unsafe {
            let _sg = StackGuard::new(state);
            check_stack(state, traits.len() as c_int + 4)?;
            raw.push_ref_at(&class.0, state);
            (*raw.extra()).native_classes.insert(ffi::lua_topointer(state, -1) as usize, TypeId::of::<T>());

            for (trait_, name, function) in qualified {
                let function = function?;
                raw.push_ref_at(&trait_.0, state);
                raw.push_ref_at(&function.0, state);
                protect_lua!(state, 3, 2, |state| ffi::lua_setqualified(state, -3, -2, name.as_ptr()))?;
                ffi::lua_pop(state, 1);
            }

            if !traits.is_empty() {
                for trait_ in &traits {
                    raw.push_ref_at(&trait_.0, state);
                }
                let n = traits.len() as c_int;
                protect_lua!(state, n + 1, 1, |state| ffi::lua_implementtraits(state, -(n + 1), n))?;
            }
        }

        Ok(class)
    }

    /// Builds a native trait named `name` in `namespace`, whose members `build` adds, and returns its trait value
    pub fn create_native_trait(
        &self,
        namespace: &str,
        name: &str,
        build: impl FnOnce(&mut NativeTraitBuilder),
    ) -> Result<Class> {
        let namespace = into_cstring(namespace, "namespace")?;
        let name = into_cstring(name, "trait name")?;
        let mut builder = NativeTraitBuilder {
            lua: self.clone(),
            list: MemberList::new(),
            needs: Vec::new(),
        };
        build(&mut builder);

        let NativeTraitBuilder { list, needs, .. } = builder;
        let trait_ = list.build(self, |state, members, count| unsafe {
            ffi::lua_newtrait(state, namespace.as_ptr(), name.as_ptr(), members, count);
        })?;
        if needs.is_empty() {
            return Ok(trait_);
        }

        let raw = self.lock();
        let state = raw.state();
        unsafe {
            let _sg = StackGuard::new(state);
            let n = needs.len() as c_int;
            check_stack(state, n + 2)?;
            raw.push_ref_at(&trait_.0, state);
            for needed in &needs {
                raw.push_ref_at(&needed.0, state);
            }
            protect_lua!(state, n + 1, 1, |state| ffi::lua_traitneeds(state, -(n + 1), n))?;
        }
        Ok(trait_)
    }
}

/// Adds the members of a native trait, as [`Lua::create_native_trait`] gives it
pub struct NativeTraitBuilder {
    lua: Lua,
    list: MemberList,
    needs: Vec<Class>,
}

impl NativeTraitBuilder {
    /// Adds a field every implementing class's objects get, starting at `default`
    pub fn field(&mut self, name: &str, default: impl IntoLua) -> &mut Self {
        let lua = self.lua.clone();
        self.list.add(name, ffi::LUA_CLASSMEMBER_FIELD, None);
        self.list.add_default(&lua, name, default);
        self
    }

    /// Adds a field each implementing class gives its objects
    pub fn expected_field(&mut self, name: &str) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_EXPECTED, None);
        self
    }

    /// Adds a method every implementing class gets, called with the object as `self`. A class may override it, and
    /// `Trait.name(obj)` still reaches this one.
    pub fn method<A, R>(&mut self, name: &str, method: impl Fn(&Lua, Object, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.add_method(name, ffi::LUA_CLASSMEMBER_METHOD, method)
    }

    /// Adds a method implementing classes can't override
    pub fn final_method<A, R>(&mut self, name: &str, method: impl Fn(&Lua, Object, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.add_method(name, ffi::LUA_CLASSMEMBER_METHOD | ffi::LUA_CLASSMEMBER_FINAL, method)
    }

    fn add_method<A, R>(&mut self, name: &str, flags: c_int, method: impl Fn(&Lua, Object, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.lua.create_function(move |lua, (this, args): (Object, MultiValue)| {
            method(lua, this, A::from_lua_multi(args, lua)?)
        });
        self.list.add(name, flags, Some(function));
        self
    }

    /// Adds a method each implementing class defines
    pub fn expected_method(&mut self, name: &str) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_METHOD | ffi::LUA_CLASSMEMBER_EXPECTED, None);
        self
    }

    /// Adds a method an implementing class may define
    pub fn optional_method(&mut self, name: &str) -> &mut Self {
        let flags = ffi::LUA_CLASSMEMBER_METHOD | ffi::LUA_CLASSMEMBER_EXPECTED | ffi::LUA_CLASSMEMBER_OPTIONAL;
        self.list.add(name, flags, None);
        self
    }

    /// Adds a static function every implementing class gets, called as `Class.name(...)`
    pub fn function<A, R>(&mut self, name: &str, function: impl Fn(&Lua, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.lua.create_function(move |lua, args: A| function(lua, args));
        self.list.add(name, ffi::LUA_CLASSMEMBER_FUNCTION, Some(function));
        self
    }

    /// Adds a function called on an implementing class, `Class:name(...)`, with the class first
    pub fn class_method<A, R>(&mut self, name: &str, method: impl Fn(&Lua, Class, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.lua.create_function(move |lua, (class, args): (Class, MultiValue)| {
            method(lua, class, A::from_lua_multi(args, lua)?)
        });
        self.list.add(name, ffi::LUA_CLASSMEMBER_CLASSMETHOD, Some(function));
        self
    }

    /// Runs `hook` with each class that implements the trait, once the class is built
    pub fn on_implemented(&mut self, hook: impl Fn(&Lua, Class) -> Result<()> + 'static) -> &mut Self {
        let function = self.lua.create_function(move |lua, class: Class| hook(lua, class));
        let flags = ffi::LUA_CLASSMEMBER_FUNCTION | ffi::LUA_CLASSMEMBER_OWN;
        self.list.add("__implemented", flags, Some(function));
        self
    }

    /// Makes the trait need `traits`, as a trait's `needs` list does: every class that implements it implements them too
    pub fn needs(&mut self, traits: Vec<Class>) -> &mut Self {
        self.needs.extend(traits);
        self
    }

    /// Adds a function every trait that needs this one gets on its value, like `inherit(traits) function` in Luwu
    pub fn traits_function<A, R>(&mut self, name: &str, function: impl Fn(&Lua, A) -> Result<R> + 'static) -> &mut Self
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let function = self.lua.create_function(move |lua, args: A| function(lua, args));
        self.list.add(name, ffi::LUA_CLASSMEMBER_FUNCTION | ffi::LUA_CLASSMEMBER_TRAITS, Some(function));
        self
    }

    /// Adds a method whose function you already have, written in Luwu or Rust. Implementing classes share it, and a
    /// class may override it.
    pub fn method_from(&mut self, name: &str, function: Function) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_METHOD, Some(Ok(function)));
        self
    }

    /// Adds a method written in Luwu: `source` is a chunk that returns the function, `self` first
    pub fn luwu_method(&mut self, name: &str, source: &str) -> &mut Self {
        self.list.add_luwu(&self.lua, name, ffi::LUA_CLASSMEMBER_METHOD, source);
        self
    }

    /// Adds a static function whose function you already have, written in Luwu or Rust
    pub fn function_from(&mut self, name: &str, function: Function) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_FUNCTION, Some(Ok(function)));
        self
    }

    /// Adds a class method (`Class:name(...)`) whose function you already have, written in Luwu or Rust
    pub fn class_method_from(&mut self, name: &str, function: Function) -> &mut Self {
        self.list.add(name, ffi::LUA_CLASSMEMBER_CLASSMETHOD, Some(Ok(function)));
        self
    }
}

