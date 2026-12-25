// Lets node run the TypeScript sources as they are: imports there have no file extension.
import { registerHooks } from "node:module";

registerHooks({
  resolve(specifier, context, next) {
    if (/^\.{1,2}\//.test(specifier) && !/\.(ts|mjs|js|json)$/.test(specifier)) specifier += ".ts";
    return next(specifier, context);
  },
});
