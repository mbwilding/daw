# FX chain controls and context menu

[Guides](../README.md) · [FX Chain](../FX.md) · [Menu reference](../MENUS.md) · [Mouse controls](../MOUSE.md)

Click an effect to edit it. Right-click its node for the commands listed here. Most commands are also available under **Track > FX > FX chain**. Select a block to use its keyboard shortcuts. Double-click a container or press Enter to open it.

Hover in a gap for a series insert or beside an effect for a parallel lane. Click **+** to pick an effect, or drag an existing effect to the same spot. Drag **Join** to a shared effect or **Output**. Click **Join** to list the available destinations. Adjust the dB value next to it to balance that lane.

In **Routing**, drag an output pin to add a send. Drag the handle on a cable or its receiving end to move that connection. Click the handle to change its destination, channels or level. Hover over the handle and click **×** to disconnect a cable without removing an effect.

| Item | Command |
| --- | --- |
| Replace FX… | `fx-replace` |
| Add container | `fx-add-container` |
| Move FX to container | `fx-move-to-container` |
| Show container contents (containers) | `fx-container-open` |
| Move FX out of container (containers) | `fx-container-unwrap` |
| Back to the chain around this container (inside one) | `fx-container-up` |
| FX chains > Load FX chain… | `fx-chain-load` |
| FX chains > Load default track FX chain | `fx-chain-load-default` |
| FX chains > Show FX chain path in explorer/finder | `fx-chain-folder` |
| FX chains > Save selected FX as chain… | `fx-chain-save-selected` |
| FX chains > Save all FX as chain… | `fx-chain-save-all` |
| FX chains > Save all FX as default chain for new tracks | `fx-chain-save-default` |
| Copy all FX | `fx-copy-all` |
| Copy selected FX | `fx-copy` |
| Cut selected FX | `fx-cut` |
| Paste FX | `fx-paste` |
| Remove selected FX | `fx-remove` |
| Remove all FX | `fx-remove-all` |
| FX bypass | `fx-bypass` |
| FX offline | `fx-offline` |
| Rename FX instance… | `fx-rename` |
| Window float selected FX (plugins) | `fx-float` |
| Show embedded UI in TCP | `fx-embed-tcp` |
| Show embedded UI in MCP | `fx-embed-mcp` |
| Chain PDC mode > Per-chain compensation | `fx-pdc-chain` |
| Chain PDC mode > Per-FX compensation (classic versions 1.0-6.19) | `fx-pdc-fx` |
| Chain PDC mode > Ignore plug-in delay | `fx-pdc-ignore` |
| Chain PDC mode > Hardware output compensation (master track only) | `fx-pdc-hardware` |
| Chain oversampling | `os-all` (local) |
| FX instance oversampling | `os` (local) |
| Force auto-bypass on silence for selected FX | `fx-auto-bypass` |
| Build multichannel routing for output of selected FX… | `fx-multichannel` |
| Pin connector… | `pins` (local) |
| Capture as a model… | `capture` (local) |
