#![cfg(feature = "luwu")]

use std::cell::RefCell;
use std::ffi::CStr;
use std::rc::Rc;

use mluau::{Class, Language, Lua, NativeClass, NativeClassBuilder, Object, Result};

fn run<R: mluau::FromLuaMulti>(lua: &Lua, source: &str) -> Result<R> {
    lua.load(source).set_language(Language::Luwu).eval()
}

thread_local! {
    static DROPPED: RefCell<Vec<f64>> = RefCell::new(Vec::new());
}

struct Duration {
    seconds: f64,
}

impl Drop for Duration {
    fn drop(&mut self) {
        DROPPED.with(|dropped| dropped.borrow_mut().push(self.seconds));
    }
}

impl NativeClass for Duration {
    const NAMESPACE: &'static CStr = c"@std/time";
    const NAME: &'static CStr = c"Duration";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class
            .field("label")
            .default("label", "duration")
            .constructor(|_, seconds: f64| Ok(Duration { seconds }))
            .method("seconds", |_, this, ()| Ok(this.seconds))
            .method_mut("add", |_, this, more: f64| {
                this.seconds += more;
                Ok(this.seconds)
            })
            .function("zero", |_, ()| Ok(0))
            .meta_method("__tostring", |_, this, ()| Ok(format!("{}s", this.seconds)));
    }
}

#[test]
fn native_class_constructs_and_runs_rust_methods() -> Result<()> {
    let lua = Lua::new();
    let class = lua.register_native_class::<Duration>()?;
    lua.globals().set("Duration", class)?;

    let (seconds, total, zero, text, kind, label): (f64, f64, i64, String, String, String) = run(
        &lua,
        r#"
        local d = Duration(1.5)
        local seconds = d:seconds()
        return seconds, d:add(2), Duration.zero(), tostring(d), typeof(d), d.label
        "#,
    )?;
    assert_eq!(seconds, 1.5);
    assert_eq!(total, 3.5);
    assert_eq!(zero, 0);
    assert_eq!(text, "3.5s");
    assert_eq!(kind, "@std/time.Duration");
    assert_eq!(label, "duration");
    Ok(())
}

#[test]
fn native_objects_borrow_their_rust_value() -> Result<()> {
    let lua = Lua::new();
    lua.globals().set("Duration", lua.register_native_class::<Duration>()?)?;

    let d: Object = run(&lua, "return Duration(4)")?;
    assert!(d.is_native::<Duration>());
    assert_eq!(d.borrow_native::<Duration>()?.seconds, 4.0);

    d.borrow_native_mut::<Duration>()?.seconds = 10.0;
    let shared = d.borrow_native::<Duration>()?;
    assert!(d.borrow_native_mut::<Duration>().is_err());
    drop(shared);

    let seconds: f64 = lua.load("local d = ... return d:seconds()").call(d)?;
    assert_eq!(seconds, 10.0);
    Ok(())
}

#[test]
fn native_borrows_keep_the_lua_state_open() -> Result<()> {
    DROPPED.with(|dropped| dropped.borrow_mut().clear());
    let lua = Lua::new();
    lua.globals().set("Duration", lua.register_native_class::<Duration>()?)?;

    let d: Object = run(&lua, "return Duration(7)")?;
    let shared = d.borrow_native::<Duration>()?;
    drop(d);
    drop(lua);
    assert_eq!(shared.seconds, 7.0);
    assert!(DROPPED.with(|dropped| dropped.borrow().is_empty()));

    // the borrow was the last thing holding the state, which drops the value as it closes
    drop(shared);
    assert_eq!(DROPPED.with(|dropped| dropped.borrow().clone()), vec![7.0]);
    Ok(())
}

#[test]
fn native_objects_drop_their_rust_value() -> Result<()> {
    DROPPED.with(|dropped| dropped.borrow_mut().clear());
    {
        let lua = Lua::new();
        lua.globals().set("Duration", lua.register_native_class::<Duration>()?)?;
        run::<()>(&lua, "local _ = Duration(7)")?;
        lua.gc_collect()?;
        lua.gc_collect()?;
        assert_eq!(DROPPED.with(|dropped| dropped.borrow().clone()), vec![7.0]);
    }
    Ok(())
}

#[test]
fn native_classes_refuse_another_value_as_self() -> Result<()> {
    let lua = Lua::new();
    lua.globals().set("Duration", lua.register_native_class::<Duration>()?)?;

    let result: Result<f64> = run(&lua, "return Duration(1).seconds({})");
    assert!(result.is_err());
    Ok(())
}

struct Gadget;

impl NativeClass for Gadget {
    const NAMESPACE: &'static CStr = c"@test/gadgets";
    const NAME: &'static CStr = c"Gadget";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class
            .constructor(|_, ()| Ok(Gadget))
            .method("title", |_, _, ()| Ok("gadget"));
    }
}

fn described_trait(lua: &Lua, implemented: Rc<RefCell<Vec<String>>>) -> Result<Class> {
    lua.create_native_trait("@test/traits", "Described", |described| {
        described
            .field("name", "nameless")
            .expected_method("title")
            .method("describe", |_, this: Object, ()| {
                let name: String = this.get("name")?;
                let title: String = this.get::<mluau::Function>("title")?.call(this.clone())?;
                Ok(format!("{name} the {title}"))
            })
            .class_method("make", |lua, class: Class, ()| class_name(lua, class))
            .on_implemented(move |lua, class: Class| {
                implemented.borrow_mut().push(class_name(lua, class)?);
                Ok(())
            });
    })
}

fn class_name(lua: &Lua, class: Class) -> Result<String> {
    lua.globals().get::<mluau::Table>("class")?.get::<mluau::Function>("name")?.call(class)
}

#[test]
fn native_traits_give_luwu_classes_rust_methods() -> Result<()> {
    let lua = Lua::new();
    let implemented = Rc::new(RefCell::new(Vec::new()));
    lua.globals().set("Described", described_trait(&lua, implemented.clone())?)?;

    let (lamp, overridden, is, made): (String, String, bool, String) = run(
        &lua,
        r#"
        class Lamp implements Described
            public function title(self)
                return "lamp"
            end
        end

        class Desk implements Described
            public name = "desk"

            public function title(self)
                return "table"
            end

            public function describe(self)
                return "a " .. Described.describe(self)
            end
        end

        local lamp = Lamp()
        return lamp:describe(), Desk():describe(), class.implements(lamp, Described), Desk:make()
        "#,
    )?;
    assert_eq!(lamp, "nameless the lamp");
    assert_eq!(overridden, "a desk the table");
    assert!(is);
    assert_eq!(made, "Desk");
    assert_eq!(*implemented.borrow(), vec!["Lamp".to_string(), "Desk".to_string()]);

    let missing: Result<()> = run(&lua, "class Empty implements Described end");
    assert!(missing.is_err());
    Ok(())
}

struct DescribedGadget;

thread_local! {
    static DESCRIBED: RefCell<Option<Class>> = const { RefCell::new(None) };
}

impl NativeClass for DescribedGadget {
    const NAMESPACE: &'static CStr = c"@test/gadgets";
    const NAME: &'static CStr = c"DescribedGadget";

    fn register(class: &mut NativeClassBuilder<Self>) {
        let described = DESCRIBED.with(|described| described.borrow().clone()).expect("set before registering");
        class
            .constructor(|_, ()| Ok(DescribedGadget))
            .method("title", |_, _, ()| Ok("gadget"))
            .qualified(&described, "describe", |_, _, ()| Ok("the qualified gadget"))
            .implements(&described);
    }
}

#[test]
fn native_classes_implement_native_traits() -> Result<()> {
    let lua = Lua::new();
    let described = described_trait(&lua, Rc::new(RefCell::new(Vec::new())))?;
    lua.globals().set("Described", described.clone())?;
    DESCRIBED.with(|slot| *slot.borrow_mut() = Some(described.clone()));
    lua.globals().set("Gadget", lua.register_native_class::<Gadget>()?)?;
    lua.globals().set("DescribedGadget", lua.register_native_class::<DescribedGadget>()?)?;

    let (plain, qualified): (String, String) = run(
        &lua,
        "local g = DescribedGadget() return g:describe(), g:Described:describe()",
    )?;
    assert_eq!(plain, "nameless the gadget");
    assert_eq!(qualified, "the qualified gadget");

    let g: Object = run(&lua, "return DescribedGadget()")?;
    let via_rust: String = g.qualified(&described, "describe")?.call(g.clone())?;
    assert_eq!(via_rust, "the qualified gadget");
    Ok(())
}

#[test]
fn native_traits_need_other_traits() -> Result<()> {
    let lua = Lua::new();
    let described = described_trait(&lua, Rc::new(RefCell::new(Vec::new())))?;
    let labeled = lua.create_native_trait("@test/traits", "Labeled", |labeled| {
        labeled.needs(vec![described.clone()]);
    })?;
    lua.globals().set("Described", described)?;
    lua.globals().set("Labeled", labeled)?;

    let (text, is): (String, bool) = run(
        &lua,
        r#"
        class Sign implements Labeled
            public function title(self)
                return "sign"
            end
        end
        local sign = Sign()
        return sign:describe(), class.implements(sign, Described)
        "#,
    )?;
    assert_eq!(text, "nameless the sign");
    assert!(is);
    Ok(())
}

struct Counter;

impl NativeClass for Counter {
    const NAMESPACE: &'static CStr = c"@test/mixed";
    const NAME: &'static CStr = c"Counter";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class.constructor(|_, ()| Ok(Counter));
        class.private_field("count");
        class.default("count", 41);
        class.method("origin", |_, _this, ()| Ok("rust"));
        class.luwu_method("next", "return function(self) return self.count + 1 end");
        class.luwu_function("double", "return function(n: number) return n * 2 end");
    }
}

#[test]
fn native_classes_mix_rust_and_luwu_members() -> Result<()> {
    let lua = Lua::new();
    lua.globals().set("Counter", lua.register_native_class::<Counter>()?)?;

    let (origin, next, doubled): (String, f64, f64) =
        run(&lua, "local c = Counter() return c:origin(), c:next(), Counter.double(21)")?;
    assert_eq!(origin, "rust");
    assert_eq!(next, 42.0);
    assert_eq!(doubled, 42.0);

    // the Luwu method reads the private field as the class's own; code outside the class can't
    assert!(run::<f64>(&lua, "return Counter().count").is_err());
    Ok(())
}

#[test]
fn native_traits_give_functions_to_traits_that_need_them() -> Result<()> {
    let lua = Lua::new();
    let codec = lua.create_native_trait("@test/traits", "Codec", |codec| {
        codec.traits_function("encode", |_, value: f64| Ok(format!("<{value}>")));
        codec.luwu_method("describe", "return function(self) return `a {class.name(class.of(self))}` end");
    })?;
    let json = lua.create_native_trait("@test/traits", "Json", |json| {
        json.needs(vec![codec.clone()]);
    })?;
    lua.globals().set("Codec", codec)?;
    lua.globals().set("Json", json)?;

    let (encoded, described, needs): (String, String, bool) = run(
        &lua,
        r#"
        class Payload implements Json end
        return Json.encode(5), Payload():describe(), class.implements(Payload(), Codec)
        "#,
    )?;
    assert_eq!(encoded, "<5>");
    assert_eq!(described, "a Payload");
    assert!(needs);
    Ok(())
}

// A native class whose constructor reads its options through `__index`, which runs script code
struct Buffered {
    words: [u64; 64],
}

impl NativeClass for Buffered {
    const NAMESPACE: &'static CStr = c"@test/stolen";
    const NAME: &'static CStr = c"Buffered";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class
            .constructor(|_, options: mluau::Table| {
                let _: mluau::Value = options.get("fill")?;
                Ok(Buffered { words: [7; 64] })
            })
            .method("first", |_, this, ()| Ok(this.words[0]));
    }
}

// A native class without a constructor, so `Bare()` makes an unconstructed object with a few bytes of native data
struct Bare;

impl NativeClass for Bare {
    const NAMESPACE: &'static CStr = c"@test/stolen";
    const NAME: &'static CStr = c"Bare";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class.field("tag");
    }
}

#[test]
fn native_constructors_refuse_objects_of_other_classes() -> Result<()> {
    let lua = Lua::new();
    lua.globals().set("Buffered", lua.register_native_class::<Buffered>()?)?;
    lua.globals().set("Bare", lua.register_native_class::<Bare>()?)?;

    // `debug.info(3, "f")` inside the options' `__index` is the running constructor. Called on another object it must
    // raise, since writing `Buffered` there writes through a null pointer for a Luwu object and past the end of a `Bare`.
    let errors: Vec<String> = run(
        &lua,
        r#"
        local constructor
        local options = setmetatable({}, { __index = function()
            constructor = debug.info(3, "f")
            return nil
        end })
        Buffered(options)
        assert(debug.info(constructor, "s") == "[C]")

        class Plain
            public x: number = 1
        end

        local errors = {}
        for _, object in { Plain(), Bare({ tag = 1 }) } do
            local ok, err = pcall(constructor, object, {})
            assert(not ok)
            table.insert(errors, tostring(err))
        end
        collectgarbage("collect")
        return errors
        "#,
    )?;

    assert_eq!(errors.len(), 2);
    for error in errors {
        assert!(error.contains("expected an object of @test/stolen.Buffered"), "{error}");
    }
    Ok(())
}

thread_local! {
    static LUA_CALLS_IN_DROP: RefCell<Vec<bool>> = RefCell::new(Vec::new());
}

struct Reentrant {
    lua: mluau::WeakLua,
}

impl Drop for Reentrant {
    fn drop(&mut self) {
        let lua = self.lua.upgrade();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lua.create_table().is_ok())).unwrap_or(false);
        LUA_CALLS_IN_DROP.with(|calls| calls.borrow_mut().push(ran));
    }
}

impl NativeClass for Reentrant {
    const NAMESPACE: &'static CStr = c"@test/gc";
    const NAME: &'static CStr = c"Reentrant";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class.constructor(|lua, ()| Ok(Reentrant { lua: lua.weak() }));
    }
}

#[test]
fn native_destructors_cant_call_into_lua() -> Result<()> {
    LUA_CALLS_IN_DROP.with(|calls| calls.borrow_mut().clear());
    let lua = Lua::new();
    lua.globals().set("Reentrant", lua.register_native_class::<Reentrant>()?)?;

    // the value is dropped in the middle of a sweep, where running Lua code would re-enter the collector
    run::<()>(&lua, "local _ = Reentrant()")?;
    lua.gc_collect()?;
    lua.gc_collect()?;
    assert_eq!(LUA_CALLS_IN_DROP.with(|calls| calls.borrow().clone()), vec![false]);
    Ok(())
}

struct Small(u8);

impl NativeClass for Small {
    const NAMESPACE: &'static CStr = c"@test/clash";
    const NAME: &'static CStr = c"Same";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class.constructor(|_, ()| Ok(Small(7)));
    }
}

struct Large([u64; 16]);

impl NativeClass for Large {
    const NAMESPACE: &'static CStr = c"@test/clash";
    const NAME: &'static CStr = c"Same";

    fn register(class: &mut NativeClassBuilder<Self>) {
        class
            .constructor(|_, ()| Ok(Large([1; 16])))
            .method("sum", |_, this, ()| Ok(this.0.iter().sum::<u64>()));
    }
}

#[test]
fn native_classes_with_the_same_names_stay_apart() -> Result<()> {
    let lua = Lua::new();
    lua.globals().set("Small", lua.register_native_class::<Small>()?)?;

    // both types are `@test/clash.Same`: the VM refuses the second class, and only the class tells the first one's
    // objects from a Large
    assert!(lua.register_native_class::<Large>().is_err());
    let small: Object = run(&lua, "return Small()")?;
    assert!(small.is_native::<Small>() && !small.is_native::<Large>());
    assert!(small.borrow_native::<Large>().is_err());
    assert!(small.borrow_native_mut::<Large>().is_err());
    assert_eq!(small.borrow_native::<Small>()?.0, 7);
    Ok(())
}
