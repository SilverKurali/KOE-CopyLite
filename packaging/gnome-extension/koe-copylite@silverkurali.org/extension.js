import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

import {ClipboardBridge} from './clipboardBridge.js';

export default class KoeCopyLiteExtension extends Extension {
    enable() {
        this._bridge = new ClipboardBridge();
        this._bridge.enable({enabled: true, takeoverSuperV: true});
    }

    disable() {
        this._bridge?.destroy();
        this._bridge = null;
    }
}
