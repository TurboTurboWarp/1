// 比較用: 公式TurboWarpのVM・レンダラ・ストレージ
const VirtualMachine = require('scratch-vm');
const RenderWebGL = require('scratch-render');
const st = require('@turbowarp/scratch-storage');
const ScratchStorage = st.ScratchStorage || st.default || st;
const {BitmapAdapter} = require('@turbowarp/scratch-svg-renderer');
const {loadFonts} = require('@turbowarp/scratch-render-fonts');
window.Reference = {VirtualMachine, RenderWebGL, ScratchStorage, BitmapAdapter, loadFonts};
