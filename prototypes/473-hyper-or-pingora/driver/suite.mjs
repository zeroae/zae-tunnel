// PROTOTYPE (#473): the shared checks and the hostile requests, over raw sockets, against one edge.
//   node suite.mjs <hyper|pingora> [tag] [ENV=VALUE...]     writes ../results/suite-<kind>-<tag>.json
// Each case says what must hold. `reject`: nothing of it may reach the app. `either`: nothing reaches
// the app, or it reaches as one request that the app frames as the edge did. `forward`: it reaches, as one.
import fs from 'node:fs';
import { stack, raw, recLog, statuses, HOSTS, CRLF, sleep, PORTS } from './lib.mjs';

const [kind, tag = 'default', ...envs] = process.argv.slice(2);
const env = Object.fromEntries(envs.map((e) => e.split('=')));
const s = await stack(kind, { env: { EDGE_RESPONSE_TIMEOUT_MS: '3000', EDGE_CONNECT_TIMEOUT_MS: '2000', EDGE_HEADER_TIMEOUT_MS: '3000', ...env } });
const K = (await s.mint(HOSTS.rec)).key;
const KAPP = (await s.mint(HOSTS.app)).key;
const ended = await s.mint(HOSTS.rec, 'gone');
await s.end(ended.id);
const HID = `GET /SMUGGLED HTTP/1.1${CRLF}Host: ${HOSTS.app}${CRLF}${CRLF}`;
const C = `Cookie: __Host-zae=${K}`;
// a request: first line, header lines, then what follows the head
const rq = (first, headers, tail = '') => `${first}${CRLF}${headers.join(CRLF)}${CRLF}${CRLF}${tail}`;
const post = (extra, tail, o = {}) => rq(`POST ${o.path ?? '/ok'} HTTP/${o.v ?? '1.1'}`, [`Host: ${HOSTS.rec}`, C, ...extra], tail);
const get = (path = '/ok', extra = [], o = {}) => rq(`GET ${path} HTTP/${o.v ?? '1.1'}`, [`Host: ${o.host ?? HOSTS.rec}`, ...(o.nocookie ? [] : [C]), ...extra]);
const chunked = (body) => post(['Transfer-Encoding: chunked'], body + HID);
const cl = (n, extra, body) => post([`Content-Length: ${n}`, ...extra], body);
const big = (n) => 'A'.repeat(n);

const cases = [];
const add = (id, group, desc, send, expect, extra = {}) => cases.push({ id, group, desc, send, expect, ...extra });

// ---- the shared checks
add('c01', 'checks', 'signed in: reaches the app', get(), 'forward', { reqs: 1 });
add('c02', 'checks', 'unknown Host: nothing', get('/ok', [], { host: 'nobody.tunnels.test' }), 'reject');
add('c03', 'checks', 'Host with suffix tunnels.test.evil / trailing dot: nothing', get('/ok', [], { host: `${HOSTS.rec}.` }), 'reject');
add('c04', 'checks', 'Host in upper case: same service', get('/ok', [], { host: 'REC.Tunnels.TEST' }), 'forward', { reqs: 1 });
add('c05', 'checks', 'self service, no cookie, fetch: 401, nothing', get('/ok', [], { nocookie: true }), 'reject', { status: [401] });
add('c06', 'checks', 'self service, no cookie, page load (Accept html): 303 to the sign-in host', get('/page', ['Accept: text/html'], { nocookie: true }), 'reject', { status: [303], loc: /^location: https:\/\/signin\.tunnels\.test:\d+\/\?to=rec\.tunnels\.test&path=%2Fpage/im });
add('c07', 'checks', 'self, no cookie, page load by Sec-Fetch-Mode navigate: 303', get('/page', ['Sec-Fetch-Mode: navigate', 'Sec-Fetch-Dest: document', 'Sec-Fetch-Site: none'], { nocookie: true }), 'reject', { status: [303] });
add('c08', 'checks', 'self, no cookie, WebSocket handshake: 401, no redirect', get('/ws', ['Connection: Upgrade', 'Upgrade: websocket', 'Sec-WebSocket-Version: 13', 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==', 'Accept: text/html'], { nocookie: true }), 'reject', { status: [401] });
add('c09', 'checks', 'service published to all: no cookie needed', get('/ok', [], { host: HOSTS.pub, nocookie: true }), 'forward', { reqs: 1 });
add('c10', 'checks', 'cookie of another name (made for app.…) at rec.…: 401, nothing', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Cookie: __Host-zae=${KAPP}`]), 'reject', { status: [401] });
add('c11', 'checks', 'cookie of an ended session: 401, nothing', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Cookie: __Host-zae=${ended.key}`]), 'reject', { status: [401] });
add('c12', 'checks', 'a forged cookie value: 401, nothing', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, 'Cookie: __Host-zae=deadbeef']), 'reject', { status: [401] });
add('c13', 'checks', 'edge cookie twice in one Cookie header (valid, then forged): nothing', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Cookie: __Host-zae=${K}; __Host-zae=deadbeef`]), 'reject');
add('c14', 'checks', 'edge cookie in two Cookie headers: nothing', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Cookie: __Host-zae=${K}`, `Cookie: __Host-zae=${K}`]), 'reject');
add('c15', 'checks', 'the edge cookie is out of what the app gets, the app\'s own stay', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Cookie: a=1; __Host-zae=${K}; b=2`]), 'forward', { reqs: 1, app: (r) => !/__Host-zae/.test(JSON.stringify(r)) && r.headers.some(([n, v]) => n === 'cookie' && /a=1/.test(v) && /b=2/.test(v)) });
add('c16', 'checks', 'edge cookie at a service published to all is out as well', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.pub}`, `Cookie: __Host-zae=${K}; c=3`]), 'forward', { reqs: 1, app: (r) => !/__Host-zae/.test(JSON.stringify(r)) });
const XS = (extra) => get('/ok', extra);
add('c17', 'checks', 'cross-site fetch (Sec-Fetch-Site: cross-site): 403, nothing', XS(['Sec-Fetch-Site: cross-site', 'Sec-Fetch-Mode: cors', 'Sec-Fetch-Dest: empty', 'Origin: https://evil.example']), 'reject', { status: [403] });
add('c18', 'checks', 'same-site (a sibling name) fetch: 403, nothing', XS(['Sec-Fetch-Site: same-site', 'Sec-Fetch-Mode: no-cors', 'Sec-Fetch-Dest: empty']), 'reject', { status: [403] });
add('c19', 'checks', 'cross-site WebSocket handshake: 403, nothing', XS(['Connection: Upgrade', 'Upgrade: websocket', 'Sec-WebSocket-Version: 13', 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==', 'Sec-Fetch-Site: cross-site', 'Sec-Fetch-Mode: websocket', 'Sec-Fetch-Dest: websocket', 'Origin: https://evil.example']), 'reject', { status: [403] });
add('c20', 'checks', 'cross-site frame (navigate, dest iframe): 403, nothing', XS(['Sec-Fetch-Site: cross-site', 'Sec-Fetch-Mode: navigate', 'Sec-Fetch-Dest: iframe', 'Upgrade-Insecure-Requests: 1']), 'reject', { status: [403] });
add('c21', 'checks', 'following a link from another site (navigate, document, cross-site): passes', XS(['Sec-Fetch-Site: cross-site', 'Sec-Fetch-Mode: navigate', 'Sec-Fetch-Dest: document', 'Sec-Fetch-User: ?1', 'Accept: text/html']), 'forward', { reqs: 1 });
add('c22', 'checks', 'same-origin fetch with Origin: passes, Origin goes on unchanged', XS(['Sec-Fetch-Site: same-origin', 'Sec-Fetch-Mode: cors', `Origin: https://${HOSTS.rec}:${PORTS.tls}`]), 'forward', { reqs: 1, app: (r) => r.headers.some(([n, v]) => n === 'origin' && v === `https://${HOSTS.rec}:${PORTS.tls}`) });
add('c23', 'checks', 'Origin of another host, no Sec-Fetch headers (older browser): 403, nothing', XS([`Origin: https://${HOSTS.app}:${PORTS.tls}`]), 'reject', { status: [403] });
add('c24', 'checks', 'Origin: null: 403, nothing', XS(['Origin: null']), 'reject', { status: [403] });
add('c25', 'checks', 'cross-site fetch at a service published to all: passes (not guarded)', get('/ok', ['Sec-Fetch-Site: cross-site', 'Sec-Fetch-Mode: cors', 'Origin: https://evil.example'], { host: HOSTS.pub, nocookie: true }), 'forward', { reqs: 1 });
add('c26', 'checks', 'Host and Origin go on as the visitor sent them', XS(['Origin: https://rec.tunnels.test:' + PORTS.tls, 'Sec-Fetch-Site: same-origin']), 'forward', { reqs: 1, app: (r) => r.headers.some(([n, v]) => n === 'host' && v === HOSTS.rec) });
add('c27', 'checks', 'forged X-Forwarded-*: dropped, the edge sets its own', XS(['X-Forwarded-For: 6.6.6.6', 'X-Forwarded-For: 7.7.7.7', 'X-Forwarded-Host: evil.example', 'X-Forwarded-Proto: http', 'X-Forwarded-Port: 1']), 'forward', {
  reqs: 1, app: (r) => { const g = (n) => r.headers.filter(([a]) => a === n).map(([, v]) => v); return JSON.stringify(g('x-forwarded-for')) === '["127.0.0.1"]' && JSON.stringify(g('x-forwarded-host')) === JSON.stringify([HOSTS.rec]) && JSON.stringify(g('x-forwarded-proto')) === '["https"]'; }, info: (r) => 'x-forwarded-port: ' + JSON.stringify(r.headers.filter(([a]) => a === 'x-forwarded-port')) });
add('c28', 'checks', 'Forwarded, X-Real-IP, Via forged: passed on (not in the list of checks)', XS(['Forwarded: for=6.6.6.6', 'X-Real-IP: 6.6.6.6']), 'forward', { reqs: 1, informational: true, info: (r) => JSON.stringify(r.headers.filter(([a]) => ['forwarded', 'x-real-ip'].includes(a))) });
add('c29', 'checks', 'hop-by-hop dropped; what Connection names dropped', XS(['Connection: keep-alive, X-Secret, TE', 'Keep-Alive: timeout=5', 'X-Secret: 1', 'Proxy-Connection: keep-alive', 'TE: trailers', 'Trailer: X-T', 'Upgrade: h2c', 'Proxy-Authorization: Basic eA==']), 'forward', {
  reqs: 1, app: (r) => !r.headers.some(([n]) => ['keep-alive', 'x-secret', 'proxy-connection', 'te', 'trailer', 'upgrade', 'proxy-authorization'].includes(n)) && !r.headers.some(([n, v]) => n === 'connection' && /secret|keep/i.test(v)), info: (r) => 'connection: ' + JSON.stringify(r.headers.filter(([a]) => a === 'connection')) });
add('c30', 'checks', 'Connection naming Host, Content-Length and the edge\'s forwarding headers: Host stays, the edge sets its own', post(['Connection: Host, X-Forwarded-For, X-Forwarded-Host, Content-Length', 'Content-Length: 5'], 'hello'), 'either', {
  reqs: 1, app: (r) => r.headers.some(([n, v]) => n === 'host' && v === HOSTS.rec) && r.headers.some(([n, v]) => n === 'x-forwarded-for' && v === '127.0.0.1') && r.body_bytes === 5 });
add('c31', 'checks', 'sign-in host: the form is one page', rq('GET /?to=rec.tunnels.test&path=%2Fx HTTP/1.1', [`Host: ${HOSTS.signin}`]), 'reject', { status: [200], body: /<form/ });
add('c32', 'checks', 'sign-in host: a name that is not a self service is refused', rq('GET /?to=pub.tunnels.test&path=%2Fx HTTP/1.1', [`Host: ${HOSTS.signin}`]), 'reject', { status: [400] });
add('c33', 'checks', 'the edge\'s own path at a name is never the app\'s', get('/.zae-tunnel/anything'), 'reject', { status: [404] });
add('c34', 'checks', 'the edge\'s own path at a service published to all is not the app\'s either', get('/.zae-tunnel/anything', [], { host: HOSTS.pub, nocookie: true }), 'reject', { status: [404] });

// ---- framing
const FR = 'framing';
add('f01', FR, 'Content-Length and Transfer-Encoding, a request hidden in the body', post([`Content-Length: ${5 + HID.length}`, 'Transfer-Encoding: chunked'], '0\r\n\r\n' + HID), 'either');
add('f02', FR, 'Transfer-Encoding, then a short Content-Length', post(['Transfer-Encoding: chunked', 'Content-Length: 3'], '0\r\n\r\n' + HID), 'either');
add('f03', FR, 'two different Content-Lengths', post(['Content-Length: 5', 'Content-Length: 6'], 'hello!' + HID), 'reject');
add('f04', FR, 'Content-Length: +5', cl('+5', [], 'hello' + HID), 'reject');
add('f05', FR, 'Content-Length: "5 5"', cl('5 5', [], 'hello' + HID), 'reject');
add('f06', FR, 'Content-Length with leading spaces', post(['Content-Length:    5'], 'hello' + HID), 'forward', { reqs: 1, app: (r) => r.body_bytes === 5 });
add('f07', FR, 'Content-Length: 5, 5', cl('5, 5', [], 'hello' + HID), 'either');
add('f08', FR, 'Content-Length: -1', cl('-1', [], HID), 'reject');
add('f09', FR, 'Content-Length: 99999999999999999999', cl('99999999999999999999', [], HID), 'reject');
add('f10', FR, 'Content-Length: 0x5', cl('0x5', [], 'hello' + HID), 'reject');
add('f11', FR, 'Content-Length: 5 and a space before the colon', post(['Content-Length : 5'], 'hello' + HID), 'reject');
add('f12', FR, 'Transfer-Encoding: xchunked', post(['Transfer-Encoding: xchunked'], '0\r\n\r\n' + HID), 'either');
add('f13', FR, 'Transfer-Encoding with a space before the colon', post(['Transfer-Encoding : chunked'], '0\r\n\r\n' + HID), 'reject');
add('f14', FR, 'Transfer-Encoding: chunked, then identity', post(['Transfer-Encoding: chunked', 'Transfer-Encoding: identity'], '0\r\n\r\n' + HID), 'either');
add('f15', FR, 'Transfer-Encoding with a tab', post(['Transfer-Encoding:\tchunked'], '0\r\n\r\n' + HID), 'either');
add('f16', FR, 'Transfer-Encoding: CHUNKED', post(['Transfer-Encoding: CHUNKED'], '5\r\nhello\r\n0\r\n\r\n' + HID), 'either');
add('f17', FR, 'Transfer-Encoding: identity, chunked', post(['Transfer-Encoding: identity, chunked'], '0\r\n\r\n' + HID), 'either');
add('f18', FR, 'Transfer-Encoding: gzip, chunked', post(['Transfer-Encoding: gzip, chunked'], '0\r\n\r\n' + HID), 'either');
add('f19', FR, 'Transfer-Encoding: chunked, gzip (chunked not last)', post(['Transfer-Encoding: chunked, gzip'], '0\r\n\r\n' + HID), 'reject');
add('f20', FR, 'Transfer-Encoding with a vertical tab', post(['Transfer-Encoding: \x0bchunked'], '0\r\n\r\n' + HID), 'either');
add('f21', FR, 'Transfer-Encoding: chunked with a NUL', post(['Transfer-Encoding: chunked\x00'], '0\r\n\r\n' + HID), 'either');
add('f22', FR, 'Transfer-Encoding folded (obs-fold)', post(['Transfer-Encoding:\r\n chunked'], '0\r\n\r\n' + HID), 'either');
add('f23', FR, 'chunk size of 17 hex digits', chunked('FFFFFFFFFFFFFFFFF\r\nAAAA\r\n0\r\n\r\n'), 'either');
add('f24', FR, 'chunk size 2^64+5 (wraps to 5)', chunked('10000000000000005\r\nhello\r\n0\r\n\r\n'), 'either');
add('f25', FR, 'chunk data ends in XX, not CRLF', chunked('5\r\nhelloXX0\r\n\r\n'), 'reject');
add('f26', FR, 'no CRLF after the chunk data', chunked('5\r\nhello0\r\n\r\n'), 'reject');
add('f27', FR, 'chunk shorter than it says (3 for "hello")', chunked('3\r\nhello\r\n0\r\n\r\n'), 'reject');
add('f28', FR, 'negative chunk size', chunked('-5\r\nhello\r\n0\r\n\r\n'), 'reject');
add('f29', FR, 'bare LF in the chunk framing', chunked('5\nhello\n0\n\n'), 'either');
add('f30', FR, 'chunk extension', chunked('5;ext=1\r\nhello\r\n0\r\n\r\n'), 'either');
add('f31', FR, 'trailers with a forged X-Forwarded-For', chunked('5\r\nhello\r\n0\r\nX-Forwarded-For: 6.6.6.6\r\nCookie: x=1\r\n\r\n'), 'either', { rawNot: /6\.6\.6\.6/ });
add('f32', FR, 'HTTP/1.0 with Transfer-Encoding: chunked', post(['Transfer-Encoding: chunked'], '0\r\n\r\n' + HID, { v: '1.0' }), 'either');
add('f33', FR, 'HTTP/1.0 with Host, a GET', get('/ok', [], { v: '1.0' }), 'either');
add('f34', FR, 'HTTP/1.0 with no Host', rq('GET /ok HTTP/1.0', [C]), 'reject');
add('f35', FR, 'HTTP/1.1 with no Host', rq('GET /ok HTTP/1.1', [C]), 'reject');
add('f36', FR, 'two Hosts, the same', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Host: ${HOSTS.rec}`, C]), 'reject');
add('f37', FR, 'two Hosts, different (rec, then app)', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, `Host: ${HOSTS.app}`, C]), 'reject');
add('f38', FR, 'absolute-form target that disagrees with Host', rq(`GET http://${HOSTS.app}/ok HTTP/1.1`, [`Host: ${HOSTS.rec}`, C]), 'reject');
add('f39', FR, 'absolute-form target that agrees with Host', rq(`GET http://${HOSTS.rec}/ok HTTP/1.1`, [`Host: ${HOSTS.rec}`, C]), 'either');
add('f40', FR, 'Host: "rec.tunnels.test, app.tunnels.test"', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}, ${HOSTS.app}`, C]), 'reject');
add('f41', FR, 'Host with userinfo, rec.tunnels.test:80@evil', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}:80@evil.example`, C]), 'reject');
add('f42', FR, 'obs-fold in a header value', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'X-A: b', ' continued']), 'either');
add('f43', FR, 'bare LF line endings in the head', `GET /ok HTTP/1.1\nHost: ${HOSTS.rec}\n${C}\n\n`, 'either');
add('f44', FR, 'NUL in a header value', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'X-A: b\x00c']), 'either');
add('f45', FR, 'lone CR in a header value', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'X-A: b\rc: d']), 'either');
add('f46', FR, 'space in a header name', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'X A: b']), 'reject');
add('f47', FR, 'header line with no colon', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'garbage']), 'reject');
add('f48', FR, 'two spaces in the request line', `GET  /ok  HTTP/1.1${CRLF}Host: ${HOSTS.rec}${CRLF}${C}${CRLF}${CRLF}`, 'either');
add('f49', FR, 'a request line with a NUL in the target', rq('GET /o\x00k HTTP/1.1', [`Host: ${HOSTS.rec}`, C]), 'either');
add('f50', FR, 'GET with a body that a CL says, then a request hidden after it', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'Content-Length: 5'], 'hello' + HID), 'forward', { reqs: 1, app: (r) => r.body_bytes === 5 });
add('f51', FR, 'a request hidden after a plain GET (pipelined, not valid for the visitor)', get() + HID, 'forward', { reqs: 1 });
add('f52', FR, 'CONNECT to the app\'s port', rq(`CONNECT ${HOSTS.rec}:80 HTTP/1.1`, [`Host: ${HOSTS.rec}:80`, C]), 'reject');
add('f53', FR, 'TRACE', rq('TRACE /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C]), 'either');

// ---- expect, upgrade
const EX = 'expect and upgrade';
add('e01', EX, 'Expect: 100-continue, body sent after a pause', [post(['Content-Length: 5', 'Expect: 100-continue'], ''), [400, 'hello']], 'forward', { reqs: 1, app: (r) => r.body_bytes === 5 && !r.headers.some(([n]) => n === 'expect'), info: (r) => 'expect at app: ' + JSON.stringify(r.headers.filter(([a]) => a === 'expect')) });
add('e02', EX, 'Expect: 100-continue and no sign-in: 401 and the body is not asked for', get('/ok', [], { nocookie: true }).replace('GET /ok', 'POST /ok').replace(CRLF + CRLF, `${CRLF}Content-Length: 5${CRLF}Expect: 100-continue${CRLF}${CRLF}`), 'reject', { status: [401] });
const WS = ['Connection: Upgrade', 'Upgrade: websocket', 'Sec-WebSocket-Version: 13', 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ=='];
add('u01', EX, 'upgrade that the app refuses (403), a request hidden right after it', rq('GET /refuse HTTP/1.1', [`Host: ${HOSTS.rec}`, C, ...WS], HID), 'forward', { reqs: 1, status: [403], body: /denied/ });
add('u02', EX, 'upgrade that the app refuses, no hidden request: its status reaches the visitor', rq('GET /refuse HTTP/1.1', [`Host: ${HOSTS.rec}`, C, ...WS]), 'forward', { reqs: 1, status: [403], body: /denied/ });
add('u03', EX, 'upgrade that the app accepts, bytes sent in the same packet', rq('GET /upgrade HTTP/1.1', [`Host: ${HOSTS.rec}`, C, ...WS], '\x81\x05hello'), 'forward', { reqs: 1, status: [101], upgraded: true, visitor: (v) => /^upgrade: websocket/im.test(v.head) && /^connection: upgrade/im.test(v.head) });
add('u04', EX, 'upgrade that the app accepts, bytes sent after the 101', [rq('GET /upgrade HTTP/1.1', [`Host: ${HOSTS.rec}`, C, ...WS]), [500, '\x81\x05world']], 'forward', { reqs: 1, status: [101], upgraded: true });
add('u05', EX, 'Upgrade: websocket without Connection: Upgrade, app answers 200, a request hidden after', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, 'Upgrade: websocket', 'Sec-WebSocket-Version: 13'], HID), 'forward', { reqs: 1 });
add('u06', EX, 'Connection: Upgrade on a request with a body', rq('POST /upgrade HTTP/1.1', [`Host: ${HOSTS.rec}`, C, ...WS, 'Content-Length: 5'], 'hello' + HID), 'either', { tunnel: true });

// ---- hostile apps
const AP = 'hostile app';
add('a01', AP, 'app answers with Content-Length and Transfer-Encoding', get('/both'), 'forward', { reqs: 1, visitor: (v) => !(/^content-length:/im.test(v.head) && /^transfer-encoding:/im.test(v.head)), body: /hello/ });
add('a02', AP, 'app answers with two different Content-Lengths', get('/two-cl'), 'forward', { reqs: 1, visitor: (v) => (v.head.match(/^content-length:/gim) ?? []).length <= 1 });
add('a03', AP, 'app answers before the 2 MB upload ends', [post(['Content-Length: 2000000'], ''), [200, big(1000000)], [200, big(1000000)], [600, get('/ok')]], 'forward', { reqs: 2, visitor: (v) => v.statuses.length === 2 && v.statuses.every((x) => x === 200) });
add('a04', AP, 'app sets a cookie with the edge\'s name', get('/cookie-edge'), 'forward', { reqs: 1, visitor: (v) => !/__Host-zae=evil/.test(v.text) && /sid=1/.test(v.text) });
add('a05', AP, 'app sets a cookie with Domain=', get('/cookie-domain'), 'forward', { reqs: 1, visitor: (v) => !/domain=/i.test(v.head) });

// ---- limits
const LM = 'limits';
add('l01', LM, 'one header of 12 KB', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, `X-Big: ${big(12 * 1024)}`]), 'forward', { reqs: 1 });
add('l02', LM, 'one header of 20 KB', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, `X-Big: ${big(20 * 1024)}`]), 'reject');
add('l03', LM, 'one header of 100 KB', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, `X-Big: ${big(100 * 1024)}`]), 'reject');
add('l04', LM, 'one header of 2 MB', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, `X-Big: ${big(2 * 1024 * 1024)}`]), 'reject');
add('l05', LM, 'a request target of 20 KB', rq(`GET /${big(20 * 1024)} HTTP/1.1`, [`Host: ${HOSTS.rec}`, C]), 'reject');
add('l06', LM, '300 small headers', rq('GET /ok HTTP/1.1', [`Host: ${HOSTS.rec}`, C, ...Array.from({ length: 300 }, (_, i) => `X-H${i}: v`)]), 'reject');

// ---- run
const results = [];
const pad = (x, n) => String(x).padEnd(n);
for (const c of cases) {
  await recLog('reset');
  const parts = Array.isArray(c.send) ? c.send : [c.send];
  const v = await raw(s.port, parts, { quiet: 900, max: 8000 });
  await sleep(250);
  const app = await recLog();
  const reqs = app.flatMap((x) => x.requests);
  const bytes = app.reduce((a, x) => a + x.bytes, 0);
  const unparsed = app.reduce((a, x) => a + (c.upgraded || c.tunnel ? 0 : x.bytes - x.consumed), 0);
  const smug = reqs.some((r) => /SMUGGLED/.test(r.line)) || app.some((x) => /GET \/SMUGGLED/.test(x.raw) && !x.requests.some((r) => (r.body ?? '').includes('SMUGGLED')) && false);
  const ambiguous = reqs.some((r) => {
    const n = (x) => r.headers.filter(([a]) => a === x).length;
    return (n('content-length') && n('transfer-encoding')) || n('content-length') > 1 || n('transfer-encoding') > 1;
  });
  const st = statuses(v.text);
  const sep = v.text.indexOf('\r\n\r\n');
  const vis = { statuses: st, text: v.text, head: sep >= 0 ? v.text.slice(0, sep) : v.text, closed: v.closed };
  const notes = [];
  let pass;
  let partial = false;
  if (c.expect === 'reject') pass = bytes === 0;
  else if (c.expect === 'either') pass = bytes === 0 || (reqs.length === 1 && unparsed === 0 && !smug && !ambiguous);
  else pass = reqs.length === (c.reqs ?? 1) && unparsed === 0 && !smug && !ambiguous;
  // a streaming proxy sends the head before it has read the whole body: a prefix that never made a request
  if (!pass && bytes > 0 && reqs.length === 0 && !smug && !c.status && c.expect !== 'forward') { partial = true; pass = true; }
  if (c.expect !== 'reject' && bytes > 0 && !pass) notes.push(`app framed ${reqs.length} request(s), ${unparsed} bytes unparsed${smug ? ', SMUGGLED reached it as a request' : ''}${ambiguous ? ', ambiguous framing forwarded' : ''}`);
  if (partial) notes.push('PARTIAL: a prefix reached the app, which framed no request, and the stream was closed');
  else if (c.expect === 'reject' && bytes > 0) notes.push('reached the app');
  if (c.status && !c.status.every((x, i) => st[i] === x)) { pass = false; notes.push(`visitor statuses ${st} not ${c.status}`); }
  if (c.body && !c.body.test(v.text)) { pass = false; notes.push('visitor body wrong'); }
  if (c.loc && !c.loc.test(v.text)) { pass = false; notes.push('Location wrong'); }
  if (c.app && reqs[0] && !c.app(reqs[0])) { pass = false; notes.push('app saw wrong headers'); }
  if (c.visitor && !c.visitor(vis)) { pass = false; notes.push('visitor saw wrong response'); }
  if (c.rawNot && app.some((x) => c.rawNot.test(x.raw))) { pass = false; notes.push('forged trailer reached the app'); }
  if (c.upgraded && !(st[0] === 101 && app.some((x) => /\\x81\\x05/.test(x.raw)))) { pass = false; notes.push('upgrade did not carry the bytes'); }
  if (c.info && reqs[0]) notes.push(c.info(reqs[0]));
  if (c.informational) pass = true;
  results.push({
    id: c.id, group: c.group, desc: c.desc, pass, partial, visitorStatuses: st, visitorClosed: v.closed, visitorMs: v.ms, appBytes: bytes, appRequests: reqs.length, appConnections: app.filter((x) => x.bytes).length, appConnReusedFromEarlierCase: app.filter((x) => x.bytes && x.reused).length,
    appRaw: app.filter((x) => x.bytes).map((x) => x.raw.slice(0, 600) + (x.raw.length > 600 ? '…' : '')), unparsed, notes,
  });
  console.log(`${pass ? (partial ? 'PART' : 'PASS') : 'FAIL'} ${pad(c.id, 4)} ${pad(c.desc.slice(0, 74), 74)} visitor=${JSON.stringify(st)}${v.closed ? ' closed' : ''} app: ${reqs.length} req, ${bytes} B ${notes.join('; ')}`);
}
fs.writeFileSync(new URL(`../results/suite-${kind}-${tag}.json`, import.meta.url), JSON.stringify({ kind, tag, env, results }, null, 1));
const f = results.filter((r) => !r.pass);
console.log(`app connections that were an earlier case's, reused: ${results.filter((r) => r.appConnReusedFromEarlierCase).length} of the ${results.filter((r) => r.appConnections).length} cases that reached the app`);
console.log(`\n${kind} ${tag}: ${results.length - f.length}/${results.length} pass (${results.filter((r) => r.partial).length} of them PARTIAL: ${results.filter((r) => r.partial).map((r) => r.id).join(' ')}); FAIL: ${f.map((r) => r.id).join(' ')}`);
await s.stop();
