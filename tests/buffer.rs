use mluau::{Compiler, Lua, Result, Value};
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn test_buffer() -> Result<()> {
    let lua = Lua::new();

    let buf1 = lua
        .load(
            r#"
        local buf = buffer.fromstring("hello")
        assert(buffer.len(buf) == 5)
        return buf
    "#,
        )
        .eval::<Value>()?;
    assert!(buf1.is_buffer());
    assert_eq!(buf1.type_name(), "buffer");

    let buf2 = lua.load("buffer.fromstring('hello')").eval::<Value>()?;
    assert_ne!(buf1, buf2);

    // Check that we can pass buffer type to Lua
    let buf1 = buf1.as_buffer().unwrap();
    let func = lua.create_function(|_, buf: Value| return buf.to_string())?;
    assert!(func.call::<String>(buf1)?.starts_with("buffer:"));

    // Check buffer methods
    assert_eq!(buf1.len(), 5);
    assert_eq!(buf1.to_vec(), b"hello");
    assert_eq!(buf1.read_bytes::<3>(1), [b'e', b'l', b'l']);
    assert_eq!(buf1.read_bytes_to_vec(1, 3), b"ell".to_vec());
    buf1.write_bytes(1, b"i");
    assert_eq!(buf1.to_vec(), b"hillo");

    let buf3 = lua.create_buffer(b"")?;
    assert!(buf3.is_empty());

    let p = buf3.to_pointer();
    assert!(!p.is_null());

    assert!(!Value::Buffer(buf3).to_pointer().is_null());

    Ok(())
}

#[test]
#[should_panic]
fn test_buffer_out_of_bounds_read() {
    let lua = Lua::new();
    let buf = lua.create_buffer(b"hello, world!").unwrap();
    _ = buf.read_bytes::<1>(13);
}

#[test]
#[should_panic]
fn test_buffer_out_of_bounds_write() {
    let lua = Lua::new();
    let buf = lua.create_buffer(b"hello, world!").unwrap();
    buf.write_bytes(14, b"!!");
}

#[test]
fn create_large_buffer() {
    let lua = Lua::new();
    let err = lua.create_buffer_with_capacity(1_073_741_824 + 1).unwrap_err(); // 1GB
    assert!(err.to_string().contains("memory allocation error"));

    // Normal buffer is okay
    let buf = lua.create_buffer_with_capacity(1024 * 1024).unwrap();
    assert_eq!(buf.len(), 1024 * 1024);
}

#[test]
fn test_buffer_cursor() -> Result<()> {
    let lua = Lua::new();
    let mut cursor = lua.create_buffer(b"hello, world")?.cursor();

    let mut data = Vec::new();
    cursor.read_to_end(&mut data)?;
    assert_eq!(data, b"hello, world");

    // No more data to read
    let mut one = [0u8; 1];
    assert_eq!(cursor.read(&mut one)?, 0);

    // Seek to start
    cursor.seek(SeekFrom::Start(0))?;
    cursor.read_exact(&mut one)?;
    assert_eq!(one, [b'h']);

    // Seek to end -5
    cursor.seek(SeekFrom::End(-5))?;
    let mut five = [0u8; 5];
    cursor.read_exact(&mut five)?;
    assert_eq!(&five, b"world");

    // Seek to current -1
    cursor.seek(SeekFrom::Current(-1))?;
    cursor.read_exact(&mut one)?;
    assert_eq!(one, [b'd']);

    // Invalid seek
    assert!(cursor.seek(SeekFrom::Current(-100)).is_err());
    assert!(cursor.seek(SeekFrom::End(1)).is_err());

    // Write data
    let buf = lua.create_buffer_with_capacity(100)?;
    cursor = buf.clone().cursor();

    cursor.write_all(b"hello, ...")?;
    cursor.seek(SeekFrom::Current(-3))?;
    cursor.write_all(b"Rust!")?;

    assert_eq!(&buf.read_bytes::<12>(0), b"hello, Rust!");

    // Writing beyond the end of the buffer does nothing
    cursor.seek(SeekFrom::End(0))?;
    assert_eq!(cursor.write(b".")?, 0);

    // Flush is no-op
    cursor.flush()?;

    Ok(())
}

#[test]
fn test_external_buffer() -> Result<()> {
    let lua = Lua::new();
    lua.set_compiler(Compiler::new().set_optimization_level(2));

    #[cfg(feature = "luau-jit")]
    lua.enable_jit(true);

    let data = b"hello, world".to_vec();
    let buf = lua.create_external_buffer(data)?;

    assert_eq!(buf.len(), 12);
    assert_eq!(buf.to_vec(), b"hello, world");

    // Ensure immutable buffers are in fact immutable
    let err = lua
        .load("local b = ...; buffer.writeu8(b, 0, 42)")
        .call::<()>(buf.clone())
        .unwrap_err();
    assert!(err.to_string().contains("immutable"));

    // Check reading in a loop from Luau
    let sum: u32 = lua
        .load(
            r#"
        local b = ...
        local sum = 0
        for i=0, buffer.len(b)-1 do
            sum = sum + buffer.readu8(b, i)
        end
        return sum
    "#,
        )
        .call(buf.clone())?;

    let expected_sum = b"hello, world".iter().map(|&b| b as u32).sum::<u32>();
    assert_eq!(sum, expected_sum);

    // Ensure memory lifecycle works on GC
    drop(buf);
    lua.gc_collect()?;

    let my_buf_creator = lua.create_function(|lua, _origbuf: mluau::String| {
        let buf: Vec<u8> = Vec::from_iter([31, 139, 8, 8, 0, 0, 0, 0, 0, 255, 100, 97, 116, 97, 0, 203, 72, 205, 201, 201, 87, 40, 201, 72, 45, 74, 213, 81, 40, 78, 77, 204, 81, 4, 0, 173, 201, 145, 45, 18, 0, 0, 0]);
        let buf = lua.create_external_buffer_mut(buf)?;
        return Ok(Value::Buffer(buf))
    })?;
    lua.globals().set("my_buf_creator", my_buf_creator)?;
    lua.sandbox(true)?;

    let first = lua
        .load("
const text = 'hello there, seal!'
const compressed = _G.my_buf_creator(text)
    
for i = 0, buffer.len(compressed)-1 do 
    print('abc', i, buffer.readu8(compressed, i))
end

return buffer.readu8(compressed, 0)
        ")
        .call::<u8>(())
        .unwrap();
    assert!(first == 31);

    Ok(())
}

#[test]
fn test_external_buffer_mut() -> Result<()> {
    let lua = Lua::new();
    let data = b"hello, world".to_vec();
    let buf = lua.create_external_buffer_mut(data)?;

    assert_eq!(buf.len(), 12);
    assert_eq!(buf.to_vec(), b"hello, world");

    // Check mutability
    lua.load("local b = ...; buffer.writeu8(b, 0, 72)")
        .call::<()>(buf.clone())?;

    assert_eq!(buf.read_bytes::<1>(0), [72]);
    assert_eq!(&buf.to_vec()[..5], b"Hello");

    // Check reading in a loop from Luau
    let sum: u32 = lua
        .load(
            r#"
        local b = ...
        local sum = 0
        for i=0, buffer.len(b)-1 do
            sum = sum + buffer.readu8(b, i)
        end
        return sum
    "#,
        )
        .call(buf.clone())?;

    let expected_sum = b"Hello, world".iter().map(|&b| b as u32).sum::<u32>();
    assert_eq!(sum, expected_sum);

    // Ensure memory lifecycle works on GC
    drop(buf);
    lua.gc_collect()?;

    Ok(())
}

#[cfg(feature = "bytes")]
#[test]
fn test_external_buffer_bytes() -> Result<()> {
    let lua = Lua::new();
    let data = bytes::Bytes::from_static(b"hello, world");
    let buf = lua.create_external_buffer(data)?;

    assert_eq!(buf.len(), 12);
    assert_eq!(buf.to_vec(), b"hello, world");

    // Check reading in a loop from Luau
    let sum: u32 = lua
        .load(
            r#"
        local b = ...
        local sum = 0
        for i=0, buffer.len(b)-1 do
            sum = sum + buffer.readu8(b, i)
        end
        return sum
    "#,
        )
        .call(buf.clone())?;

    let expected_sum = b"hello, world".iter().map(|&b| b as u32).sum::<u32>();
    assert_eq!(sum, expected_sum);

    // GC
    drop(buf);
    lua.gc_collect()?;

    Ok(())
}

#[cfg(feature = "bytes")]
#[test]
fn test_external_buffer_bytes_sliced_and_cloned() -> Result<()> {
    let lua = Lua::new();
    let original_data = bytes::Bytes::from_static(b"prefix: hello, world :suffix");

    // Slice it to get a shifted pointer
    let sliced_data = original_data.slice(8..20);

    // Clone it
    let cloned_data = sliced_data.clone();

    // Use sliced_data in one buffer
    let buf1 = lua.create_external_buffer(sliced_data)?;
    assert_eq!(buf1.len(), 12);
    assert_eq!(buf1.to_vec(), b"hello, world");

    // Use cloned_data in another buffer
    let buf2 = lua.create_external_buffer(cloned_data)?;
    assert_eq!(buf2.len(), 12);
    assert_eq!(buf2.to_vec(), b"hello, world");

    // Check reading in Luau
    let sum1: u32 = lua
        .load(
            r#"
        local b = ...
        local sum = 0
        for i=0, buffer.len(b)-1 do
            sum = sum + buffer.readu8(b, i)
        end
        return sum
    "#,
        )
        .call(buf1.clone())?;

    let sum2: u32 = lua
        .load(
            r#"
        local b = ...
        local sum = 0
        for i=0, buffer.len(b)-1 do
            sum = sum + buffer.readu8(b, i)
        end
        return sum
    "#,
        )
        .call(buf2.clone())?;

    let expected_sum = b"hello, world".iter().map(|&b| b as u32).sum::<u32>();
    assert_eq!(sum1, expected_sum);
    assert_eq!(sum2, expected_sum);

    // GC both
    drop(buf1);
    drop(buf2);
    lua.gc_collect()?;

    Ok(())
}

#[test]
fn test_external_buffer_with_data() -> Result<()> {
    let lua = Lua::new();
    let data = b"hello, world".to_vec();
    let buf = lua.create_external_buffer(data)?;

    assert_eq!(buf.len(), 12);

    // Downcast to Vec<u8>
    let vec_ref = buf.clone().with_data::<Vec<u8>>();
    assert!(vec_ref.is_some());
    assert_eq!(*vec_ref.unwrap(), b"hello, world");

    // Try downcasting to wrong type
    let wrong_ref = buf.clone().with_data::<Vec<u16>>();
    assert!(wrong_ref.is_none());

    // Try downcasting a normal (non-external) buffer
    let normal_buf = lua.create_buffer(b"hello")?;
    assert!(normal_buf.with_data::<Vec<u8>>().is_none());

    #[cfg(feature = "bytes")]
    {
        let bytes_data = bytes::Bytes::from("hello, bytes");
        let bytes_buf = lua.create_external_buffer(bytes_data.clone())?;

        let bytes_ref = bytes_buf.with_data::<bytes::Bytes>();
        assert!(bytes_ref.is_some());
        assert_eq!(bytes_ref.unwrap().as_ref(), b"hello, bytes");
    }

    Ok(())
}

#[test]
fn test_external_buffer_arc() -> Result<()> {
    use std::sync::Arc;
    let lua = Lua::new();
    let data = Arc::new(b"hello, Arc".to_vec());
    let buf = lua.create_external_buffer(data.clone())?;

    assert_eq!(buf.len(), 10);
    assert_eq!(buf.to_vec(), b"hello, Arc");

    let arc_ref = buf.clone().with_data::<Arc<Vec<u8>>>();
    assert!(arc_ref.is_some());
    assert!(Arc::ptr_eq(&arc_ref.unwrap(), &data));

    // Ensure memory lifecycle works on GC
    assert_eq!(Arc::strong_count(&data), 2);
    drop(buf);
    lua.gc_collect()?;
    lua.gc_collect()?;
    assert_eq!(Arc::strong_count(&data), 1);

    Ok(())
}

// Lua code can write to a mutable external buffer's bytes, so no `&T` to its backing store may exist
#[test]
fn test_external_buffer_mut_with_data_gives_none() -> Result<()> {
    let lua = Lua::new();
    let buf = lua.create_external_buffer_mut(vec![0u8; 4])?;

    assert!(buf.with_data_ref::<Vec<u8>>().is_none());
    assert!(buf.clone().with_data::<Vec<u8>>().is_none());

    lua.load("buffer.writeu8(...)").call::<()>((buf.clone(), 0, 7))?;
    assert_eq!(buf.to_vec(), [7, 0, 0, 0]);

    Ok(())
}

// An external buffer mluau didn't make holds a userdata pointer that isn't an ErasedHeader, even when its first bytes
// look like one
#[test]
fn test_foreign_external_buffer_with_data_gives_none() -> Result<()> {
    use std::any::TypeId;
    use std::ffi::c_void;

    #[repr(C)]
    struct LookalikeHeader {
        type_id: TypeId,
        drop_fn: unsafe fn(*mut c_void),
        data: Vec<u8>,
    }

    unsafe fn never_called(_: *mut c_void) {}

    let mut bytes = [1u8, 2, 3, 4];
    let lookalike = Box::into_raw(Box::new(LookalikeHeader {
        type_id: TypeId::of::<Vec<u8>>(),
        drop_fn: never_called,
        data: Vec::new(),
    }));

    let lua = Lua::new();
    let buf: mluau::Buffer = unsafe {
        lua.exec_raw((), |state| {
            mluau::ffi::lua_newexternalbuffer(
                state,
                bytes.len(),
                bytes.as_mut_ptr() as *mut c_void,
                lookalike as *mut c_void,
                None,
                mluau::ffi::LUA_BHOST_IMMUTABLE,
            );
        })?
    };

    assert!(buf.with_data_ref::<Vec<u8>>().is_none());
    assert!(buf.clone().with_data::<Vec<u8>>().is_none());

    drop(buf);
    drop(lua);
    drop(unsafe { Box::from_raw(lookalike) });
    Ok(())
}

// The `collections` library's buffer views hold a pointer to the container's block
#[cfg(feature = "luwu")]
#[test]
fn test_collections_buffer_view_with_data_gives_none() -> Result<()> {
    let lua = Lua::new();
    let view: mluau::Buffer = lua.load("return collections.Vec(1, 2, 3):buffer()").eval()?;

    assert!(view.with_data_ref::<Vec<f64>>().is_none());
    assert!(view.with_data::<Vec<u8>>().is_none());

    Ok(())
}

// A buffer from `create_external_buffer` still gives its backing store after others are collected
#[test]
fn test_external_buffer_with_data_after_collection() -> Result<()> {
    let lua = Lua::new();
    for _ in 0..8 {
        lua.create_external_buffer(vec![0u8; 16])?;
    }
    lua.gc_collect()?;

    let buf = lua.create_external_buffer(vec![9u8; 3])?;
    lua.gc_collect()?;
    assert_eq!(&**buf.with_data_ref::<Vec<u8>>().unwrap(), &vec![9u8; 3]);

    Ok(())
}
