//! REAPER compatibility checks. The local project check only reports counts.
#[test]
fn duplicating_imported_folders_keeps_automation_on_the_copied_send() {
    use daw_core::{Edit, Target};
    let rpp = "<REAPER_PROJECT
      <TRACK
        NAME Folder
        ISBUS 1 1
      >
      <TRACK
        NAME Source
      >
      <TRACK
        NAME Return
        ISBUS 2 -1
        AUXRECV 1 0 1 0 0 0 0 0 0 -1:U 0 -1 ''
        <AUXVOLENV
          ACT 1 -1
          PT 0 0.5 0
        >
      >
    >";
    let mut p = daw_core::rpp::read(rpp, std::path::Path::new(".")).unwrap();
    let ids: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
    let original = p.tracks[1].sends[0].id;
    let (edit, copies) = Edit::duplicate_tracks(&p, &ids).unwrap();
    let undo = edit.apply(&mut p).unwrap();
    let reopened = daw_core::file::from_str(&daw_core::file::to_string(&p).unwrap()).unwrap();
    let source = reopened.track(copies[1]).unwrap();
    assert_eq!(source.parent, Some(copies[0]));
    assert_eq!(source.sends[0].to, copies[2]);
    let send = source.sends[0].id;
    assert_ne!(send, original);
    assert!(source.automation.iter().any(|a| a.target == Target::SendVolume { send }));
    undo.apply(&mut p).unwrap();
    assert_eq!(p.tracks.len(), 3);
    assert_eq!(p.tracks[1].sends[0].id, original);
}

#[test]
#[ignore = "set DAW_REAPER_PROJECTS to a platform-separated list of RPP paths"]
fn recent_sessions_keep_their_structure_and_plugin_state() {
    let paths = std::env::var_os("DAW_REAPER_PROJECTS").unwrap();
    let (mut songs, mut tracks, mut sends, mut items, mut plugins) = (0, 0, 0, 0, 0);
    for path in std::env::split_paths(&paths) {
        let raw = std::fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&raw);
        let p = daw_core::rpp::read(&text, path.parent().unwrap()).unwrap_or_else(|_| panic!("import failed in project {songs}"));
        let count = text.lines().filter(|l| l.split_whitespace().next() == Some("<TRACK")).count();
        assert_eq!(p.tracks.len(), count, "track count in project {songs}");
        let serialized = daw_core::file::to_string(&p).unwrap_or_else(|_| panic!("save failed in project {songs}"));
        let q = daw_core::file::from_str(&serialized).unwrap_or_else(|_| panic!("reopen failed in project {songs}"));
        assert_eq!(p.tracks.len(), q.tracks.len());
        for (a, b) in p.tracks.iter().zip(&q.tracks) {
            assert_eq!((a.id, a.parent, a.color), (b.id, b.parent, b.color));
            assert!(a.sends == b.sends && a.automation == b.automation, "routing in project {songs}");
            assert_eq!(a.items.len(), b.items.len());
            sends += a.sends.len();
            items += a.items.len();
            tracks += 1;
        }
        let inventory = |project: &daw_core::Project| {
            let mut inventory = Vec::new();
            for chain in std::iter::once(&project.master.fx).chain(project.tracks.iter().flat_map(|t| [&t.fx, &t.input_fx])) {
                for slot in daw_core::container::walk(chain) {
                    if let Some(r) = &slot.plugin { inventory.push((r.id.clone(), r.state.clone(), r.params.clone())); }
                }
            }
            inventory
        };
        let before = inventory(&p);
        plugins += before.len();
        assert!(before == inventory(&q), "plugin state in project {songs}");
        songs += 1;
    }
    assert!(songs > 0);
    eprintln!("{songs} sessions, {tracks} tracks, {items} items, {sends} sends, {plugins} plug-ins");
}
