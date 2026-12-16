// PROTOTYPE #480: the waker's own lines since a time.
import { awsJson } from './lib.mjs';
export const wakerLines = (since) => awsJson('logs', 'filter-log-events', '--log-group-name', '/aws/lambda/zae-tunnel-proto-480-waker', '--start-time', String(Math.floor(since * 1000)), '--filter-pattern', 'WAKE', '--query', 'events[].message')
  .map((m) => JSON.parse(m.slice(m.indexOf('{')))).filter((l) => l.t0 >= since && l.path !== "/__health" && l.path);
