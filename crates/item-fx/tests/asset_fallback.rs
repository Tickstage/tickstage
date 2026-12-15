//! 包内资源始终优先；只读补充层不应影响目录读者、其他线程或后续工程。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use studio_item_fx::pack::{AssetFallback, AssetKind};
use studio_item_fx::{texture, AssetLibrary, Diagnostic, ResourceLocation};

struct Memory([u8; 4]);

impl AssetFallback for Memory {
    fn read(&self, kind: AssetKind, loc: &ResourceLocation) -> Result<Option<Vec<u8>>, Diagnostic> {
        assert_eq!(loc.to_string(), "minecraft:block/paint");
        match kind {
            AssetKind::Texture => Ok(Some(texture::encode_png(1, 1, &self.0))),
            AssetKind::TextureMeta => Ok(None),
            _ => panic!("意外读取 {kind:?}"),
        }
    }
}

fn dir(name: &str) -> PathBuf {
    let pack = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fallback-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&pack).unwrap();
    pack
}

fn sample(mut lib: AssetLibrary) -> Option<Vec<u8>> {
    let loc = ResourceLocation::parse("minecraft:block/paint").unwrap();
    let id = lib.load_texture(&loc);
    let t = lib.texture(id);
    (!t.missing).then(|| t.frames[0].clone())
}

#[test]
fn scoped_fallback_is_thread_local_and_restored_on_error_and_unwind() {
    let pack = dir("scope");
    let open = || AssetLibrary::open(&pack).unwrap();
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    assert_eq!(sample(open()), None);
    let bound = AssetLibrary::with_scoped_fallback(Arc::new(Memory(red)), || {
        assert_eq!(sample(open()), Some(red.to_vec()));
        let result = AssetLibrary::with_scoped_fallback(Arc::new(Memory(blue)), || {
            assert_eq!(sample(open()), Some(blue.to_vec()));
            Err::<(), _>("load failed")
        });
        assert!(result.is_err());
        assert_eq!(sample(open()), Some(red.to_vec()));
        let panic = std::panic::catch_unwind(|| AssetLibrary::with_scoped_fallback(Arc::new(Memory(blue)), || panic!("abort")));
        assert!(panic.is_err());
        assert_eq!(sample(open()), Some(red.to_vec()));
        std::thread::scope(|s| assert_eq!(s.spawn(|| sample(open())).join().unwrap(), None));
        open()
    });
    assert_eq!(sample(bound), Some(red.to_vec()));
    assert_eq!(sample(open()), None);
    assert!(pack.read_dir().unwrap().next().is_none());
}

#[test]
fn own_png_never_inherits_external_metadata_and_corruption_is_not_masked() {
    struct Unexpected;
    impl AssetFallback for Unexpected {
        fn read(&self, kind: AssetKind, _: &ResourceLocation) -> Result<Option<Vec<u8>>, Diagnostic> {
            panic!("包内有 PNG，不应访问补充资源 {kind:?}")
        }
    }
    let pack = dir("priority");
    let png = pack.join("assets/minecraft/textures/block/paint.png");
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    let green = [0, 255, 0, 255];
    std::fs::write(&png, texture::encode_png(1, 1, &green)).unwrap();
    let open = || AssetLibrary::open_with_fallback(&pack, Arc::new(Unexpected)).unwrap();
    assert_eq!(sample(open()), Some(green.to_vec()));
    std::fs::write(&png, b"damaged").unwrap();
    assert_eq!(sample(open()), None);
}
