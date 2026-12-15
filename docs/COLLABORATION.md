# Collaboration

Collaborate > Host a session lets others work on the open project from their own computers, with no server in between. It gives an invite code to send them, which carries this computer's addresses, the port (47800 unless set under `collab` in the settings) and a password; the router is asked to open the port by UPnP, and the People panel says whether it did. Without that, people on the same network can still join, and others need the port forwarded or a VPN both are on, such as Tailscale. Collaborate > Join takes the code, or the host's name or address and the password.

![Collaboration in DAW](images/collab-host.png)

Everyone can change the song and the mix: items, notes, effects, automation, markers, tempo, volume, pan and mute. Each change reaches the host, which passes it on, so everyone hears the same mix within a moment. Solo, arming, inputs, monitoring, the playhead and the view are each person's own; right click a track's M to mute it for yourself only. Undo takes back your own changes.

Anyone can record. Their take's level, or the notes they play, grow on everyone's screen as they come in, in their color, and the file goes to the host as it records, so it's there when they stop. Files reach whoever lacks them. MIDI plays through each person's own instruments; when someone lacks one of the host's plugins, the host renders that track up to the plugin and sends it, and they hear the render with the rest of the track's chain, fader and sends still live.

The People panel (the dots in the toolbar) lists who's in, where each is playing or recording, and has Follow the host's playback and Play for everyone; others' playheads show on the timeline with their names. Over MCP the `collaborate` tool hosts, joins, leaves and lists people, and `get_state` has the session under `collab`.

[All guides](README.md)
