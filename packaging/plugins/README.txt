daw's built-in effects as plugins

daw.vst3 and daw.clap each hold every built-in effect: EQ, Multiband, Compressor, Gate,
Delay, Reverb, Convolution, Limiter, Clipper, Transient, Saturation, De-esser, Chorus,
Flanger, Phaser, Frequency shifter, Dimension, Filter, Utility, Amp and Cab. They sound
exactly as they do inside daw.

Copy them where your host looks for plugins:

  Windows  daw.vst3 to C:\Program Files\Common Files\VST3\
           daw.clap to C:\Program Files\Common Files\CLAP\
  macOS    daw.vst3 to ~/Library/Audio/Plug-Ins/VST3/
           daw.clap to ~/Library/Audio/Plug-Ins/CLAP/
  Linux    daw.vst3 to ~/.vst3/
           daw.clap to ~/.clap/

Effects with a sidechain listen to it once their External sidechain parameter is on.
