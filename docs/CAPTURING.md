# Capturing your own gear

[User guide](README.md) · [FX chain controls](reference/fx.md) · [Licensing review](LICENSING.md)

![Capture in DAW](images/fx-capture.png)

Amp uses a local `.nam` model. Cab can load a WAV impulse response or use a synthesized cabinet. Supply files you created or have permission to use. Store them outside the source tree. The app and the CLAP and VST3 packages ship without captures or cabinet impulses.

## Load a model or impulse

1. Keep a dry recording so you can compare different setups on the same performance.
2. Load a `.nam` model in Amp. The app’s model library searches your captures and the folders you add. The `models` MCP tool also lists and loads models.
3. For an amp-only model, load your cabinet impulse response in Cab after Amp. An empty Cab passes audio through. For a full rig that already includes a cabinet, leave Cab empty or bypass it.
4. Save the project and keep the source files available when moving to another machine.

## Create a capture in the app

Choose a block or chain you have permission to capture. Select **Capture as a model** from its menu or use the `capture` MCP tool. For hardware, use **Capture gear** in Amp or the `capture_hardware` tool. Check the device routing and return level before training. A hardware capture represents one setting of the physical controls.

Give the model a descriptive name and select the appropriate gear type. Compare the trained model with the original using the same dry recording and matched levels. Listen for differences in the attack, sustained notes and quiet passages before relying on it. Keep the original setup until you have checked the saved model after reopening it.
