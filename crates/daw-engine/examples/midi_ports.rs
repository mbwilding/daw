fn main() {
    let ports = daw_engine::Engine::midi_outputs();
    println!("outputs: {ports:?}");
    let Some(name) = ports.first() else { return };
    let mut p = daw_core::Project::default();
    let mut t = p.new_track();
    t.midi_out = Some(daw_core::MidiOut { port: name.clone(), channel: 0 });
    p.tracks.push(t);
    let mut engine = daw_engine::Engine::start(&p, &Default::default(), std::sync::Arc::new(|| {}));
    engine.sync(&p, |_| None);
    println!("opened {name}: {}", engine.midi_output_open(name));
}
