use std::ffi::{CStr, CString};
use std::os::raw::c_int;

use crate::error::{Error, Result};
use crate::function::Function;
use crate::state::{ExtraData, Lua};

pub use heap_dump::HeapDump;
pub use require::{NavigateError, Require, TextRequirer};

pub static ENABLED_FFLAGS: &[&str] = &[
    "LuauIntegerType2",
    "LuwuExternallyManagedBuffers",
    "LuwuExternalString",
    #[cfg(feature = "luwu")]
    "LuwuClasses",
    // traits, which native traits (`create_native_trait`) and the `ast` and `serialization` libraries need
    #[cfg(feature = "luwu")]
    "LuwuTraits",
    #[cfg(feature = "none-primitive")]
    "LuwuNonePrimitive",
    "LuwuFatCClosure",
    "LuwuManagedReferences2",
    "LuwuPcallMulti",
    "LuwuStringExtensions",
    // string.lowercase/uppercase/casefold/encoding/transcode/textlen/textsub and utf8.graphemes/normalize/sub/reverse
    "DebugLuwuUnicodeText",
    // names in .luwu files may use Unicode letters (XID_Start/XID_Continue), normalized to NFC
    "DebugLuwuUnicodeIdentifiers",
    // strings longer than 16 bytes hash 16 bytes at a time; each VM reads it once when it's created
    "LuwuFastStringHash",
    // string.format and interpolated strings compile to a fastcall (LBF_STRING_FORMAT)
    "LuwuStringFormatFastcall",
    // the @[inline(reason)] attribute: parsed, and honored by the compiler
    "DebugLuwuEncourageInline",
    "DebugLuwuBufferBatched",
    "DebugLuwuBufferComparison",
    // destructuring; positional patterns `.(a, b)` compile to LOP_GETPOSITIONAL only with it on
    "LuwuDestructuring",
    // the runtime `types` library: the values `v.type` gives for primitive types
    #[cfg(feature = "luwu")]
    "DebugLuwuRuntimeTypesLibrary",
    // `debug.fflags`, which lists the boolean fast flags
    #[cfg(feature = "luwu")]
    "DebugLuwuFFlagsReflection",
    // the Analysis C API (luwu_analysis_*), which gives no checker without it
    #[cfg(feature = "luwu-analysis")]
    "DebugLuwuRuntimeAnalysis",
    // the `collections` library; it also needs LuwuClasses and LuwuNonePrimitive, and stays closed without them
    #[cfg(feature = "luwu")]
    "DebugLuwuBuiltinClasses",
    "DebugLuwuAstLibrary",
    // the `bundle` library and `.(a, b)` values; it also needs LuwuClasses
    #[cfg(feature = "luwu")]
    "DebugLuwuBundles",
    // `try` expressions, which give an `Ok` or `Err`
    #[cfg(feature = "luwu")]
    "DebugLuwuTryExpressions",
    // the `?` ok operators (`a ? b`, `x ?= v`, `x?.y`) and `__ok`
    #[cfg(feature = "luwu")]
    "DebugLuwuOkOperators",
    // integer literals (`7int`, `255u8`), the `integer` library and the `Error` variants it raises; it needs LuwuClasses
    #[cfg(feature = "luwu")]
    "DebugLuwuIntegers",
    // the `serialization` library; it also needs LuwuClasses and LuwuTraits, and stays closed without them
    #[cfg(feature = "luwu")]
    "DebugLuwuSerialization",
    // member types declared in a class or trait (`type Resolution = ...` in a class body)
    #[cfg(feature = "luwu")]
    "DebugLuwuNestedDeclarations",
    // `symbol` declarations and the symbol values `Some` and `Ok` become
    #[cfg(feature = "luwu")]
    "DebugLuwuTags",
    // getfenv and setfenv raise; proper tail calls need it
    "LuwuNoFenv",
    // `return f(...)` reuses the caller's stack frame (LOP_TAILCALL)
    "DebugLuwuProperTailCalls",
    // `math` and `vector` extensions (`math.ulp`, `vector.ulp` and the folded constants)
    "LuwuMathExtensions",
    // positional class fields (`1: string`)
    #[cfg(feature = "luwu")]
    "DebugLuwuNamelessFields"
];

pub static RESTRICTED_FFLAGS: &[&str] = &[
    "LuauIntegerType2",
    "LuwuExternallyManagedBuffers",
    "LuwuExternalString",
    // the `luwu` feature
    "LuwuClasses",
    // none primitive
    "LuwuNonePrimitive",
    // internally needed
    "LuwuFatCClosure",
    "LuwuManagedReferences2",
    "LuwuPcallMulti"
];

// Since Luau has some missing standard functions, we re-implement them here

impl Lua {
    /// Create a custom Luau `require` function using provided [`Require`] implementation to find
    /// and load modules.
    pub fn create_require_function<R: Require + 'static>(&self, require: R) -> Result<Function> {
        require::create_require_function(self, require)
    }

    /// Set the memory category for subsequent allocations from this Lua state.
    ///
    /// The category "main" is reserved for the default memory category.
    /// Maximum of 255 categories can be registered.
    /// The category is set per Lua thread (state) and affects all allocations made from that
    /// thread.
    ///
    /// Return error if too many categories are registered or if the category name is invalid.
    ///
    /// See [`Lua::heap_dump`] for tracking memory usage by category.
    pub fn set_memory_category(&self, category: &str) -> Result<()> {
        let lua = self.lock();

        if category.contains(|c| !matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_')) {
            return Err(Error::runtime("invalid memory category name"));
        }
        let cat_id = unsafe {
            let extra = ExtraData::get(lua.state());
            match ((*extra).mem_categories.iter().enumerate())
                .find(|&(_, name)| name.as_bytes() == category.as_bytes())
            {
                Some((id, _)) => id as u8,
                None => {
                    let new_id = (*extra).mem_categories.len() as u8;
                    if new_id == 255 {
                        return Err(Error::runtime("too many memory categories registered"));
                    }
                    (*extra).mem_categories.push(CString::new(category).unwrap());
                    new_id
                }
            }
        };
        unsafe { ffi::lua_setmemcat(lua.state(), cat_id as i32) };

        Ok(())
    }

    /// Dumps the current Lua VM heap state.
    ///
    /// The returned `HeapDump` can be used to analyze memory usage.
    /// It's recommended to call [`Lua::gc_collect`] before dumping the heap.
    pub fn heap_dump(&self) -> Result<HeapDump> {
        let lua = self.lock();
        unsafe { heap_dump::HeapDump::new(lua.state()).ok_or_else(|| Error::runtime("unable to dump heap")) }
    }

    pub(crate) unsafe fn configure_luau(&self) -> Result<()> {        
        let globals = self.globals();

        globals.raw_set("collectgarbage", self.create_c_function(lua_collectgarbage)?)?;

        // Set `_VERSION` global to include version number
        // The environment variable `LUAU_VERSION` set by the build script
        if let Some(version) = ffi::luau_version() {
            globals.raw_set("_VERSION", format!("Luau {version}"))?;
        }

        // Enable default `require` implementation
        let require = self.create_require_function(require::TextRequirer::new())?;
        self.globals().raw_set("require", require)?;

        // `luaopen_base` makes `none` a global, which only Luwu scripts get. Without the `luwu` feature the embedder
        // exposes it if its scripts should name it.
        #[cfg(all(feature = "none-primitive", not(feature = "luwu")))]
        globals.raw_set("none", crate::Value::Nil)?;

        // Register the `class` global table when the user-defined-classes runtime fastflag is
        // enabled, mirroring what Luau's own `luaL_openlibs` does internally when that flag is on.

        // The runtime `types` library (DebugLuwuRuntimeTypesLibrary, enabled above). It opens before the libraries that add
        // their types to it. The `luwu-analysis` feature is what will add the checker's functions to it.
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luaL_requiref(state, ffi::LUA_TYPESLIBNAME, ffi::luaopen_types, 1)
            })?;
        }

        // `types.register`, `types.analyze` and the queries, over a checker the state owns (DebugLuwuRuntimeAnalysis,
        // enabled above)
        #[cfg(all(feature = "luwu", feature = "luwu-analysis"))]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luwu_analysis_extendtypes(state);
            })?;
        }

        // Register the `class` library if the `luwu` feature is enabled
        // we know LuwuClasses is enabled because
        // - we just enabled it right above
        // - it not allowed to be disabled while the `luwu` feature is active
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luaL_requiref(state, ffi::LUA_CLASSLIBNAME, ffi::luaopen_class, 1)
            })?;
        }

        // The `collections` library of builtin classes (DebugLuwuBuiltinClasses, enabled above). It needs classes and
        // the `none` primitive, which is the empty option.
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luaL_requiref(state, ffi::LUA_COLLECTIONSLIBNAME, ffi::luaopen_collections, 1)
            })?;
        }

        // The `bundle` library, which `.(a, b)` values build their bundles with (DebugLuwuBundles, enabled above)
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luaL_requiref(state, ffi::LUA_BUNDLELIBNAME, ffi::luaopen_bundle, 1)
            })?;
        }

        // Options and results: the `Ok`, `Err` and `Some` classes and `None` as globals, which `try` builds its results
        // from (DebugLuwuTryExpressions, enabled above). They need classes and the `none` primitive.
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luaopen_result(state);
            })?;
        }

        // The `integer` library (DebugLuwuIntegers, enabled above). `integer.Mode` is a builtin class, and
        // `integer.suffixes` is a bundle when the bundle library is open, so it opens after bundles and results.
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::luaL_requiref(state, ffi::LUA_INTLIBNAME, ffi::luaopen_integer, 1)
            })?;
        }

        // The `serialization` library (DebugLuwuSerialization, enabled above) reads and writes JSON and Luwon. luwu's
        // `luaopen_require` opens it, but mluau builds its own `require`.
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::lua_pop(state, ffi::luaopen_serialization(state));
            })?;
        }

        // The `ast` library (DebugLuwuAstLibrary, enabled above). It needs the class, collections and result libraries,
        // so it opens after them.
        #[cfg(feature = "luwu")]
        {
            let lua = self.lock();
            let state = lua.state();
            protect_lua!(state, 0, 0, |state| {
                ffi::lua_pop(state, ffi::luaopen_ast(state));
            })?;
        }

        Ok(())
    }
}

unsafe extern "C-unwind" fn lua_collectgarbage(state: *mut ffi::lua_State) -> c_int {
    let option = ffi::luaL_optstring(state, 1, cstr!("collect"));
    let option = CStr::from_ptr(option);
    let arg = ffi::luaL_optinteger(state, 2, 0);
    let is_sandboxed = (*ExtraData::get(state)).sandboxed;
    match option.to_str() {
        Ok("collect") if !is_sandboxed => {
            ffi::lua_gc(state, ffi::LUA_GCCOLLECT, 0);
            0
        }
        Ok("stop") if !is_sandboxed => {
            ffi::lua_gc(state, ffi::LUA_GCSTOP, 0);
            0
        }
        Ok("restart") if !is_sandboxed => {
            ffi::lua_gc(state, ffi::LUA_GCRESTART, 0);
            0
        }
        Ok("count") => {
            let kbytes = ffi::lua_gc(state, ffi::LUA_GCCOUNT, 0) as ffi::lua_Number;
            let kbytes_rem = ffi::lua_gc(state, ffi::LUA_GCCOUNTB, 0) as ffi::lua_Number;
            ffi::lua_pushnumber(state, kbytes + kbytes_rem / 1024.0);
            1
        }
        Ok("step") if !is_sandboxed => {
            let res = ffi::lua_gc(state, ffi::LUA_GCSTEP, arg as _);
            ffi::lua_pushboolean(state, res);
            1
        }
        Ok("isrunning") if !is_sandboxed => {
            let res = ffi::lua_gc(state, ffi::LUA_GCISRUNNING, 0);
            ffi::lua_pushboolean(state, res);
            1
        }
        _ => ffi::luaL_error(state, cstr!("collectgarbage called with invalid option")),
    }
}

mod heap_dump;
mod json;
mod require;
