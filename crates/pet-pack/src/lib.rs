pub mod manifest;
pub mod registry;
pub mod sandbox;
pub mod shimeji;

pub use manifest::{
    AudioSpec, CanvasSpec, PackManifest, PackMeta, PhysicsSpec, PropSpec, RenderMode, RigSpec,
    SpringPartSpec, StateSpec, PACK_SCHEMA_VERSION,
};
pub use registry::{
    compute_sha256_hex, download_and_install_pack, fetch_registry_https, validate_https_url,
    verify_and_load_downloaded_pack, verify_sha256_hex, PackRegistry, RegistryEntry, RegistryError,
};
pub use sandbox::{
    load_petpack_from_bytes, load_petpack_or_fallback, validate_asset_bytes, validate_entry_path,
    LoadedPetPack, PackError, PackLoadOutcome, MAX_COMPRESSION_RATIO, MAX_FILE_COUNT,
    MAX_IMAGE_DIM, MAX_UNCOMPRESSED_BYTES,
};
pub use shimeji::{import_shimeji_dir, import_shimeji_zip, parse_shimeji_actions_xml};

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    use super::*;

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn tiny_valid_png() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[255u8; 2 * 2 * 4]).unwrap();
        }
        out
    }

    fn valid_manifest_toml(schema_version: u32) -> String {
        format!(
            r#"
[pack]
schema_version = {schema_version}
id = "test-cat"
name = "Test Cat"
render_mode = "layered_rig"

[states.idle]
body = "layers/idle.png"
fps = 4
"#
        )
    }

    #[test]
    fn rejects_zip_slip_path() {
        let bytes = build_zip(&[("../../evil.txt", b"boom")]);
        assert!(matches!(
            load_petpack_from_bytes(&bytes),
            Err(PackError::PathTraversal(_))
        ));
    }

    #[test]
    fn rejects_zip_bomb_high_ratio_and_oversize() {
        // 500 KB of zeroes compresses to < 1 KB (ratio >> 50:1).
        let payload = vec![b'A'; 500 * 1024];
        let bytes = build_zip(&[("notes.txt", &payload)]);
        assert!(matches!(
            load_petpack_from_bytes(&bytes),
            Err(PackError::CompressionRatioExceeded(_))
        ));
    }

    #[test]
    fn rejects_forbidden_extensions() {
        for bad in ["payload.exe", "scripts/hack.js", "run.ps1", "lib.wasm"] {
            assert!(matches!(
                validate_entry_path(bad),
                Err(PackError::ForbiddenExtension(_))
            ));
        }
    }

    #[test]
    fn rejects_ntfs_ads_and_reserved_names() {
        assert!(matches!(
            validate_entry_path("layers/a:b.png"),
            Err(PackError::AlternateDataStream(_))
        ));
        assert!(matches!(
            validate_entry_path("layers/CON.png"),
            Err(PackError::ReservedFileName(_))
        ));
        assert!(matches!(
            validate_entry_path("NUL.txt"),
            Err(PackError::ReservedFileName(_))
        ));
        assert!(matches!(
            validate_entry_path("C:/windows/system32/a.png"),
            Err(PackError::PathTraversal(_))
        ));
    }

    #[test]
    fn rejects_unsafe_svg_with_script_or_external_url() {
        let script_svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";
        assert!(matches!(
            validate_asset_bytes("layers/x.svg", script_svg),
            Err(PackError::UnsafeSvg(_))
        ));
        let ext_svg = b"<svg xmlns='http://www.w3.org/2000/svg'><image href='https://evil.example/x.png'/></svg>";
        assert!(matches!(
            validate_asset_bytes("layers/x.svg", ext_svg),
            Err(PackError::UnsafeSvg(_))
        ));
    }

    #[test]
    fn corrupt_toml_and_unknown_schema_fall_back_cleanly() {
        let corrupt = build_zip(&[("manifest.toml", b"invalid = [toml")]);
        assert!(matches!(
            load_petpack_from_bytes(&corrupt),
            Err(PackError::InvalidManifest(_))
        ));

        let bad_ver = valid_manifest_toml(99);
        let ver_zip = build_zip(&[("manifest.toml", bad_ver.as_bytes())]);
        assert!(matches!(
            load_petpack_from_bytes(&ver_zip),
            Err(PackError::UnsupportedSchemaVersion(99))
        ));

        let missing = std::env::temp_dir().join("nonexistent_petpack_xyz.petpack");
        assert!(matches!(
            load_petpack_or_fallback(&missing),
            PackLoadOutcome::FallbackDefault { .. }
        ));
    }

    #[test]
    fn shimeji_xml_rejects_xxe_and_billion_laughs() {
        let xxe = r#"<?xml version="1.0"?>
<!DOCTYPE foo [ <!ENTITY xxe SYSTEM "file:///etc/passwd"> ]>
<Mascot><Action Name="&xxe;"/></Mascot>"#;
        assert!(matches!(
            parse_shimeji_actions_xml(xxe),
            Err(PackError::UnsafeXml(_))
        ));

        let laughs = r#"<!DOCTYPE lolz [
<!ENTITY lol "lol">
<!ENTITY lol2 "&lol;&lol;&lol;">
]><Mascot/>"#;
        assert!(matches!(
            parse_shimeji_actions_xml(laughs),
            Err(PackError::UnsafeXml(_))
        ));

        let safe = r#"<Mascot><ActionList><Action Name="Walk"/><Action Name="Sit"/></ActionList></Mascot>"#;
        let actions = parse_shimeji_actions_xml(safe).unwrap();
        assert_eq!(actions, vec!["Walk", "Sit"]);
    }

    #[test]
    fn valid_petpack_loads_and_resolves_state_fallback_chain() {
        let png = tiny_valid_png();
        let manifest = valid_manifest_toml(PACK_SCHEMA_VERSION);
        let bytes = build_zip(&[
            ("manifest.toml", manifest.as_bytes()),
            ("preview.png", &png),
            ("layers/idle.png", &png),
        ]);
        let pack = load_petpack_from_bytes(&bytes).expect("valid pack should load");
        assert_eq!(pack.manifest.pack.id, "test-cat");
        assert!(pack.manifest.resolve_state("coyote_shock").is_some(), "should fall back to idle");
        assert!(pack.manifest.resolve_state("vibing_music").is_some(), "should fall back to idle");
        assert!(pack.manifest.resolve_state("petted").is_some(), "should fall back to idle");
    }

    #[test]
    fn official_noctis_and_selene_packs_pass_sandbox() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");
        for (rel, expected_id) in [
            ("assets/default-pet/noctis.petpack", "noctis"),
            ("assets/packs/selene.petpack", "selene"),
        ] {
            let path = root.join(rel);
            assert!(path.exists(), "missing official pack: {}", path.display());
            match load_petpack_or_fallback(&path) {
                PackLoadOutcome::Loaded(pack) => {
                    assert_eq!(pack.manifest.pack.schema_version, PACK_SCHEMA_VERSION);
                    assert_eq!(pack.manifest.pack.id, expected_id);
                    assert_eq!(
                        pack.manifest.pack.render_mode,
                        crate::manifest::RenderMode::SpriteSheet
                    );
                    assert!(pack.manifest.canvas.auto_flip_x);
                    for req in [
                        "idle",
                        "idle_blink",
                        "walk_1",
                        "walk_2",
                        "walk_3",
                        "walk_4",
                        "wave",
                        "sleep",
                        "dragged",
                        "drag_swing",
                        "petted",
                        "vibing_music",
                        "coding_buddy",
                        "celebrate",
                        "coyote_shock",
                        "jump",
                        "land_squish",
                        "holding",
                        "compress_stomp",
                        "perch",
                        "stretch",
                        "peek",
                        "climb_1",
                        "climb_2",
                    ] {
                        let st = pack.manifest.resolve_state(req).expect("state exists");
                        let body = st.body.as_deref().expect("body path");
                        assert!(pack.assets.contains_key(body), "missing asset {body} in {rel}");
                    }
                }
                PackLoadOutcome::FallbackDefault { reason } => {
                    panic!("official pack {rel} rejected by sandbox: {reason}");
                }
            }
        }
    }

    #[test]
    fn shimeji_zip_import_accepts_nested_valid_and_rejects_zip_slip_or_xxe() {
        let png = tiny_valid_png();
        let tmp_dir = std::env::temp_dir().join(format!("noctis_shimeji_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let good_zip = tmp_dir.join("good_shimeji.zip");
        let good_bytes = build_zip(&[
            ("shimejiee/img/Shimeji/shime1.png", &png),
            ("shimejiee/img/Shimeji/shime2.png", &png),
            ("shimejiee/img/Shimeji/shime3.png", &png),
            ("shimejiee/img/Shimeji/shime11.png", &png),
            ("shimejiee/conf/actions.xml", br#"<Mascot><Action Name="Walk"/></Mascot>"#),
            ("shimejiee/Shimeji-ee.jar", b"ignored-jar-bytes"),
        ]);
        std::fs::write(&good_zip, &good_bytes).unwrap();
        let out_pack = tmp_dir.join("good.petpack");
        let manifest = import_shimeji_zip(&good_zip, &out_pack, "good-shimeji")
            .expect("valid nested shimeji zip should import");
        assert!(manifest.states.contains_key("walk_1"));
        assert!(manifest.states.contains_key("walk_2"));
        assert!(manifest.states.contains_key("perch"));

        let slip_zip = tmp_dir.join("slip.zip");
        let slip_bytes = build_zip(&[("../../evil.png", &png)]);
        std::fs::write(&slip_zip, &slip_bytes).unwrap();
        assert!(matches!(
            import_shimeji_zip(&slip_zip, &tmp_dir.join("slip.petpack"), "slip"),
            Err(PackError::PathTraversal(_))
        ));

        let xxe_zip = tmp_dir.join("xxe.zip");
        let xxe_bytes = build_zip(&[
            ("shimejiee/img/Shimeji/shime1.png", &png),
            (
                "shimejiee/conf/actions.xml",
                br#"<!DOCTYPE foo [<!ENTITY xxe "boom">]><Mascot/>"#,
            ),
        ]);
        std::fs::write(&xxe_zip, &xxe_bytes).unwrap();
        assert!(matches!(
            import_shimeji_zip(&xxe_zip, &tmp_dir.join("xxe.petpack"), "xxe"),
            Err(PackError::UnsafeXml(_))
        ));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn duplicate_and_case_variant_entries_are_rejected() {
        let manifest: &[u8] = b"[pack]\nschema_version = 1\nid = \"x\"\nname = \"X\"\nversion = \"1\"\nauthor = \"T\"\nrender_mode = \"sprite_sheet\"\n";
        let bytes = build_zip(&[("manifest.toml", manifest), ("MANIFEST.TOML", manifest)]);
        assert!(load_petpack_from_bytes(&bytes).is_err());
        assert!(validate_entry_path("sprites/idle.png.").is_err());
        assert!(validate_entry_path("sprites/idle.png ").is_err());
    }
}
