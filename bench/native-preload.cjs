// TTW_NATIVE: 別に作った dist/native/<platform>-<arch> を使う (前の版と比べるとき)
const why = require('../native/preload.cjs').install(process.env.TTW_NATIVE && {dir: process.env.TTW_NATIVE});
if (why) console.error(why);
