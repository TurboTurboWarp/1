// エディター (scratch-gui 等) に組み込むときに使う、src/host.rs と対になる定義。

/** rt.state() の1件の並び */
export const STATE = [
    'ptr', 'sprite', 'original', 'x', 'y', 'direction', 'size', 'volume', 'costume', 'visible', 'style', 'draggable', 'layer',
    'color', 'fisheye', 'whirl', 'pixelate', 'mosaic', 'brightness', 'ghost',
    'penDown', 'penColor', 'penSaturation', 'penBrightness', 'penTransparency', 'penShade', 'penSize', 'penR', 'penG', 'penB', 'penA', 'think'
];
/** 'style' の番号 → Scratch の回転方法 */
export const STYLES = ['all around', 'left-right', "don't rotate"];
/** rt.set_state の kind */
export const KIND = {x: 0, y: 1, direction: 2, size: 3, visible: 4, style: 5, draggable: 6, costume: 7, volume: 8};

/** 全スプライトの状態を読む。all: クローンも含める */
export const readState = (core, all = false) => {
    const at = core.rt.state(all ? 1 : 0) >>> 0, n = core.rt.state_count();
    const v = new Float64Array(core.memory.buffer, at, n * STATE.length);
    return Array.from({length: n}, (_, i) => Object.fromEntries(STATE.map((k, j) => [k, v[i * STATE.length + j]])));
};
/** 変数・リストの値。t: readState の ptr (省略時は元のスプライト) */
export const readVar = (core, i, t = 0) => JSON.parse(core.text(core.rt.var_json(i, t)));

// src/ir.rs が TurboWarp と同じ意味で実装しているブロック。命令を足したらここにも足す (無ければ組み込み側が従来の VM へ回すだけで、壊れはしない)。
// 音楽・翻訳・ビデオ等は再生画面用の簡易な代用なので含めない
const OPCODES = {
    argument: 'reporter_boolean reporter_string_number',
    colour: 'picker',
    control: 'all_at_once clear_counter create_clone_of delete_this_clone for_each forever get_counter if if_else incr_counter repeat repeat_until start_as_clone stop wait wait_until while',
    data: 'addtolist changevariableby deletealloflist deleteoflist hidelist hidevariable insertatlist itemnumoflist itemoflist lengthoflist listcontainsitem listcontents replaceitemoflist setvariableto showlist showvariable variable',
    event: 'broadcast broadcast_menu broadcastandwait whenbackdropswitchesto whenbroadcastreceived whenflagclicked whengreaterthan whenkeypressed whenstageclicked whenthisspriteclicked whentouchingobject',
    looks: 'backdropnumbername changeeffectby changesizeby cleargraphiceffects costumenumbername goforwardbackwardlayers gotofrontback hide nextbackdrop nextcostume say sayforsecs seteffectto setsizeto show size switchbackdropto switchbackdroptoandwait switchcostumeto think thinkforsecs',
    motion: 'changexby changeyby direction glidesecstoxy glideto goto gotoxy ifonedgebounce movesteps pointindirection pointtowards setrotationstyle setx sety turnleft turnright xposition yposition',
    operator: 'add and contains divide equals gt join length letter_of lt mathop mod multiply not or random round subtract',
    pen: 'changePenColorParamBy changePenHueBy changePenShadeBy changePenSizeBy clear penDown penUp setPenColorParamTo setPenColorToColor setPenHueToNumber setPenShadeToNumber setPenSizeTo stamp',
    procedures: 'call definition prototype return',
    sensing: 'answer askandwait coloristouchingcolor current dayssince2000 distanceto keypressed loudness mousedown mousex mousey of online resettimer setdragmode timer touchingcolor touchingobject userid username',
    sound: 'changeeffectby changevolumeby cleareffects play playuntildone seteffectto setvolumeto sounds_menu stopallsounds volume',
    tw: 'getLastKeyPressed'
};
export const SUPPORTED = new Set(Object.entries(OPCODES).flatMap(([k, l]) => l.split(' ').map(n => `${k}_${n}`)));

/** この実行系で動かせないブロックの opcode。空なら全部動く。project: project.json を読んだもの */
export const unsupported = project => {
    const bad = new Set();
    for (const t of project.targets) {
        for (const b of Object.values(t.blocks)) {
            if (Array.isArray(b) || SUPPORTED.has(b.opcode)) continue;
            // メニュー: 入力なし・フィールド1つの影ブロックは、その値がそのまま使われる
            if (b.shadow && !Object.keys(b.inputs || {}).length && Object.keys(b.fields || {}).length === 1) continue;
            bad.add(b.opcode);
        }
    }
    return [...bad];
};
