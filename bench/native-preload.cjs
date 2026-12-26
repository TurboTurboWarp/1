const why = require('../native/preload.cjs').install();
if (why) console.error(why);
