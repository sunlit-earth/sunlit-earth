use super::*;

/// Decision 32. A render that never found the textures still produces a
/// 640x360 PNG, so the verification renders the same scene twice: once
/// against a directory the job creates and leaves empty, which is the grid
/// by construction, and once with the variable unset, which is the lookup a
/// user's machine does.
#[test]
fn the_bundles_verification_renders_the_grid_and_the_bundle_and_nothing_between() {
    for target in Target::ALL {
        let bundle = Verification::Bundle {
            exe: "/b/sunlit-earth",
            empty: "/e",
        };
        let job = verify_job(target, &bundle);
        assert_eq!(job.matches("render --output").count(), 2, "{target}: {job}");
        assert!(job.contains(GRID_FILE), "{target}: {job}");
        assert!(job.contains(SMOKE_FILE), "{target}: {job}");
        assert!(job.contains("--width 640"), "{target}: {job}");
        assert!(job.contains("--height 360"), "{target}: {job}");
        // The empty directory is made by the job rather than assumed, and
        // made empty rather than found empty.
        assert!(job.contains("mkdir"), "{target}: {job}");

        // The second render must see no `SUNLIT_EARTH_TEXTURES` at all, or
        // it would be testing the variable rather than the bundle. The
        // grid render is the last place the name may appear.
        let last_set = job
            .rfind("SUNLIT_EARTH_TEXTURES")
            .expect("the grid render sets it");
        let last_render = job.rfind("render --output").expect("two renders");
        assert!(last_set < last_render, "{target}: {job}");

        // And nothing runs from inside the bundle, because a
        // working-directory-relative `textures` would answer before the
        // walk-up the bundle's layout depends on.
        let root = match target {
            Target::Windows => crate::provider::GUEST_ROOT_WINDOWS,
            Target::Linux => crate::provider::GUEST_ROOT_LINUX,
        };
        assert!(
            job.contains(&format!("cd {root}")) || job.contains(&format!("cd /d \"{root}\"")),
            "{target}: {job}"
        );
    }

    // The fallback is the plan's own verification: one render, and no
    // textures directory to name, because there are none to find.
    for target in Target::ALL {
        let loose = verify_job(
            target,
            &Verification::Loose {
                exe: "/b/sunlit-earth",
            },
        );
        assert_eq!(
            loose.matches("render --output").count(),
            1,
            "{target}: {loose}"
        );
        assert!(
            !loose.contains("SUNLIT_EARTH_TEXTURES"),
            "{target}: {loose}"
        );
        assert!(!loose.contains(GRID_FILE), "{target}: {loose}");
    }
}
