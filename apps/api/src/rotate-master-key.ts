import { runRotateMasterKey } from './crypto/rotate-master-key.command.js';

void runRotateMasterKey(process.argv.slice(2), process.env).then((code) => {
  process.exitCode = code;
});
