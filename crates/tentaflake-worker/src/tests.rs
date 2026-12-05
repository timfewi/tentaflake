use super::*;
use std::os::unix::fs::symlink;

fn temp_dir(name: &str) -> PathBuf {
    let root = std::env::var_os("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .expect("crate is in the workspace crates directory")
                .join("target/test-tmp")
        });
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "tentaflake-worker-test-{}-{}-{}",
        name,
        std::process::id(),
        unix_seconds()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn identifiers_are_strict() {
    assert!(validate_identifier("job", "build_1", 64).is_ok());
    for value in ["", "UPPER", "-leading", "../escape", "has.dot"] {
        assert!(validate_identifier("job", value, 64).is_err(), "{value}");
    }
}

#[test]
fn action_classes_enforce_external_approval() {
    assert!(!ActionClass::LocalReversible.needs_approval());
    assert!(ActionClass::ExternalReversible.needs_approval());
    assert!(ActionClass::Financial.needs_approval());
    assert!(!ActionClass::Forbidden.needs_approval());
}

#[test]
fn direct_operator_commands_adopt_the_declared_worker_group() {
    assert_eq!(
        worker_group_action(0, 0, 10_000).unwrap(),
        WorkerGroupAction::Adopt
    );
    assert_eq!(
        worker_group_action(0, 10_000, 10_000).unwrap(),
        WorkerGroupAction::Keep
    );
    assert!(worker_group_action(1000, 1000, 10_000).is_err());
}

#[test]
fn runtime_log_policy_matches_backend() {
    let mut docker = Command::new("docker");
    append_runtime_log_policy(&mut docker, "docker");
    let docker_args = docker
        .get_args()
        .map(|argument| argument.to_string_lossy())
        .collect::<Vec<_>>();
    assert_eq!(
        docker_args,
        vec![
            "--log-driver=local",
            "--log-opt=max-size=1m",
            "--log-opt=max-file=1",
            "--log-opt=compress=false",
        ]
    );

    let mut podman = Command::new("podman");
    append_runtime_log_policy(&mut podman, "podman");
    let podman_args = podman
        .get_args()
        .map(|argument| argument.to_string_lossy())
        .collect::<Vec<_>>();
    assert_eq!(
        podman_args,
        vec!["--log-driver=k8s-file", "--log-opt=max-size=1m"]
    );
}

#[test]
fn workspace_copy_drops_host_ownership() {
    assert!(WORKSPACE_INIT_SCRIPT.contains("--no-preserve=ownership"));
    assert!(!WORKSPACE_INIT_SCRIPT.contains("cp -a"));
    assert!(WORKSPACE_INIT_SCRIPT.contains(".tentaflake-worker-complete"));
    assert!(WORKSPACE_INIT_SCRIPT.contains("trap 'exit \"$status\"' USR1"));
    assert!(!WORKSPACE_INIT_SCRIPT.contains("exec \"$@\""));
}

#[test]
fn completion_markers_are_strict_and_include_the_exit_code() {
    let marker = parse_completion_marker(b"TFW1:0123456789abcdef0123456789abcdef:17\n").unwrap();
    assert_eq!(marker.exit_code, 17);
    assert_eq!(marker.raw, "TFW1:0123456789abcdef0123456789abcdef:17");

    for invalid in [
        b"TFW1:short:0\n".as_slice(),
        b"TFW1:0123456789abcdef0123456789abcdeg:0\n".as_slice(),
        b"TFW1:0123456789abcdef0123456789abcdef:256\n".as_slice(),
        b"TFW2:0123456789abcdef0123456789abcdef:0\n".as_slice(),
    ] {
        assert!(parse_completion_marker(invalid).is_none());
    }
}

#[test]
fn artifact_tar_import_is_bounded_and_normalizes_permissions() {
    let mut builder = tar::Builder::new(Vec::new());
    let mut directory = tar::Header::new_gnu();
    directory.set_entry_type(tar::EntryType::dir());
    directory.set_mode(0o700);
    directory.set_size(0);
    directory.set_cksum();
    builder
        .append_data(&mut directory, "./nested", io::empty())
        .unwrap();
    let mut file = tar::Header::new_gnu();
    file.set_entry_type(tar::EntryType::file());
    file.set_mode(0o700);
    file.set_size(4);
    file.set_cksum();
    builder
        .append_data(&mut file, "./nested/tool", b"test".as_slice())
        .unwrap();
    let archive = builder.into_inner().unwrap();

    let destination = temp_dir("artifact-import");
    assert_eq!(
        import_artifact_tar(archive.as_slice(), &destination, 4, 2).unwrap(),
        2
    );
    assert_eq!(fs::read(destination.join("nested/tool")).unwrap(), b"test");
    assert_eq!(
        fs::metadata(destination.join("nested"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o750
    );
    assert_eq!(
        fs::metadata(destination.join("nested/tool"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o750
    );

    let limited = temp_dir("artifact-import-limited");
    assert!(import_artifact_tar(archive.as_slice(), &limited, 3, 2).is_err());
    fs::remove_dir_all(destination).unwrap();
    fs::remove_dir_all(limited).unwrap();
}

#[test]
fn artifact_tar_import_rejects_links_and_unsafe_paths() {
    assert!(normalize_archive_path(Path::new("../escape")).is_err());
    assert!(normalize_archive_path(Path::new("/absolute")).is_err());

    let mut builder = tar::Builder::new(Vec::new());
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::symlink());
    link.set_mode(0o777);
    link.set_size(0);
    link.set_link_name("/etc/passwd").unwrap();
    link.set_cksum();
    builder
        .append_data(&mut link, "escape", io::empty())
        .unwrap();
    let archive = builder.into_inner().unwrap();
    let destination = temp_dir("artifact-import-link");
    let error = import_artifact_tar(archive.as_slice(), &destination, 1024, 10).unwrap_err();
    assert!(error.contains("link or special file"), "{error}");
    assert!(!destination.join("escape").exists());
    fs::remove_dir_all(destination).unwrap();
}

#[test]
fn bounded_reader_rejects_oversize_content() {
    let root = temp_dir("bounded-reader");
    let path = root.join("request");
    fs::write(&path, b"12345").unwrap();
    let mut file = File::open(path).unwrap();
    assert!(read_bounded(&mut file, 4).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn secure_open_rejects_workspace_symlink() {
    let root = temp_dir("openat2");
    let real = root.join("real");
    let alias = root.join("alias");
    fs::create_dir(&real).unwrap();
    symlink(&real, &alias).unwrap();
    assert!(open_path_no_symlinks(&real).is_ok());
    assert!(open_path_no_symlinks(&alias).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn secure_open_fallback_rejects_unsafe_components() {
    let root = temp_dir("openat-fallback");
    let real = root.join("real");
    let alias = root.join("alias");
    fs::create_dir(&real).unwrap();
    symlink(&real, &alias).unwrap();

    assert!(open_path_no_symlinks_fallback(&real).is_ok());
    assert!(open_path_no_symlinks_fallback(&alias).is_err());
    assert!(open_path_no_symlinks_fallback(Path::new("relative")).is_err());
    assert!(open_path_no_symlinks_fallback(&real.join("../real")).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn oversized_snapshot_directory_is_rejected_before_copying_entries() {
    let source = temp_dir("snapshot-entry-limit-source");
    let destination = temp_dir("snapshot-entry-limit-destination");
    for index in 0..128 {
        fs::write(source.join(format!("entry-{index:03}")), b"data").unwrap();
    }
    let source_fd = open_path_no_symlinks(&source).unwrap();
    let mut budget = CopyBudget {
        bytes_left: 1024,
        entries_left: 1,
    };
    let error =
        copy_directory_fd(source_fd.as_raw_fd(), &destination, &mut budget, true).unwrap_err();
    assert_eq!(error, "snapshot entry limit exceeded");
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
    assert_eq!(budget.entries_left, 1);
    assert_eq!(budget.bytes_left, 1024);
    fs::remove_dir_all(source).unwrap();
    fs::remove_dir_all(destination).unwrap();
}

#[test]
fn snapshot_is_bounded_and_skips_control_directory() {
    let source = temp_dir("snapshot-source");
    let destination = temp_dir("snapshot-destination");
    fs::write(source.join("code.rs"), b"fn main() {}\n").unwrap();
    fs::create_dir(source.join("private")).unwrap();
    fs::set_permissions(source.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(source.join("private/secret"), b"private\n").unwrap();
    fs::set_permissions(
        source.join("private/secret"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    fs::create_dir(source.join(".tentaflake-worker")).unwrap();
    fs::write(source.join(".tentaflake-worker/secret"), b"request").unwrap();
    let source_fd = open_path_no_symlinks(&source).unwrap();
    let mut budget = CopyBudget {
        bytes_left: 1024,
        entries_left: 10,
    };
    copy_directory_fd(source_fd.as_raw_fd(), &destination, &mut budget, true).unwrap();
    assert!(destination.join("code.rs").is_file());
    use std::os::unix::fs::MetadataExt;
    let private_dir = fs::metadata(destination.join("private")).unwrap();
    let private = fs::metadata(destination.join("private/secret")).unwrap();
    assert_eq!(private_dir.mode() & 0o777, 0o750);
    assert_eq!(private.mode() & 0o777, 0o640);
    assert!(!destination.join(".tentaflake-worker").exists());

    let limited = temp_dir("snapshot-limited");
    let mut budget = CopyBudget {
        bytes_left: 2,
        entries_left: 10,
    };
    assert!(copy_directory_fd(source_fd.as_raw_fd(), &limited, &mut budget, true).is_err());
    fs::remove_dir_all(source).unwrap();
    fs::remove_dir_all(destination).unwrap();
    fs::remove_dir_all(limited).unwrap();
}

#[test]
fn result_log_is_capped() {
    let output = Output {
        status: failure_status(),
        stdout: vec![b'a'; 10],
        stderr: vec![b'b'; 10],
    };
    let (log, truncated) = bounded_combined_log(output, 12);
    assert_eq!(log.len(), 12);
    assert!(truncated);
}

#[test]
fn shared_result_permissions_preserve_existing_setgid() {
    assert_eq!(hardened_shared_directory_mode(0o2755), 0o2750);
    assert_eq!(hardened_shared_directory_mode(0o2750), 0o2750);
    assert_eq!(hardened_shared_directory_mode(0o0755), 0o0750);

    let root = temp_dir("shared-result-mode");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o0755)).unwrap();
    harden_shared_directory(&root).unwrap();
    let mode = fs::metadata(&root).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o0750);
    harden_shared_directory(&root).unwrap();
    assert_eq!(
        fs::metadata(&root).unwrap().permissions().mode() & 0o7777,
        0o0750
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn job_guard_cleans_abandoned_snapshot() {
    let root = temp_dir("job-guard");
    let job = root.join("job");
    fs::create_dir(&job).unwrap();
    fs::write(job.join("snapshot"), b"fixture").unwrap();
    {
        let _guard = JobDirectoryGuard::new(job.clone());
    }
    assert!(!job.exists());
    fs::remove_dir_all(root).unwrap();
}
