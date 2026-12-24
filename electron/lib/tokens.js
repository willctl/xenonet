// Actors' tokens (docs/design/actors/interface.md, section 2, "Tokens";
// docs/design/direction.md, "Authorization"): Biscuits minted by XenoNet's
// service, written as xenonet_actor_<base64url>. The prefix makes a leaked
// token easy to recognize, by people and by secret scanners. Only the
// service says whether one is a token; here it's only its shape. A token
// is shown once and travels only as Authorization: Bearer, never in a URL.
const TOKEN = /^xenonet_actor_[A-Za-z0-9_-]{64,16384}$/;
export const isToken = (s) => typeof s === "string" && TOKEN.test(s);
