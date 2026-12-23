// Stale and conflicting facts, end to end with real models (docs/stale-facts.md):
//
//   node scripts/stale-eval.mjs [--held-out] [--runs 2] [--only id,id] [--bin <folder with xenolith>] [--no-review]
//
// Each case is a made-up shared context. The real curator files its notes and goes through what they
// replaced, the pages named in `review` get a cleanup's look (--no-review leaves it out), and then
// fresh Claude Code sessions, which know only the memory, are asked questions from it. It needs Claude
// Code signed in, and costs up to 100 short Sonnet runs a set. Nothing outside .tmp/ is written.
//
// It reports: questions about now answered right, and with a stale fact; questions about the past
// (HISTORY); pages that still state the old fact; and the traps, where a fact must NOT change. The
// held-out cases were written after the protocol and must not be used to tune it: add new ones here
// when they have been.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { rustBin } from '../test/impl.mjs';

const repo = fileURLToPath(new URL('..', import.meta.url));
const args = process.argv.slice(2);
const opt = (n) => {
  const i = args.indexOf(n);
  return i < 0 ? null : args[i + 1];
};
const RUNS = Number(opt('--runs') || 1);
const ONLY = opt('--only')?.split(',');
const LINT = !args.includes('--no-review');
const EXE = process.platform === 'win32' ? '.exe' : '';
const bin = opt('--bin') || path.dirname(rustBin());
const cli = path.join(bin, `xenolith${EXE}`);
const svc = path.join(bin, `xenolith-service${EXE}`);
const pointer = fs.readFileSync(path.join(repo, 'protocol', 'POINTER.md'), 'utf8');
fs.mkdirSync(path.join(repo, '.tmp'), { recursive: true });
const W = fs.mkdtempSync(path.join(repo, '.tmp', 'stale-'));

// Three hundred pages of made-up words, so that a case is a small part of a large memory.
const FILLER = (() => {
  let seed = 7;
  const rnd = (n) => (seed = (seed * 48271) % 2147483647) % n;
  const word = () => Array.from({ length: 2 + rnd(3) }, () => 'bcdfglmnprstv'[rnd(13)] + 'aeiou'[rnd(5)]).join('');
  const words = Array.from({ length: 4000 }, word);
  const text = (n) => Array.from({ length: n }, () => words[Math.floor(4000 * (rnd(1000) / 1000) ** 3)]).join(' ');
  return Array.from({ length: 300 }, (_, i) => [`p${i}-${words[i]}`, text(3), text(14), Array.from({ length: 4 }, () => `## ${text(2)}\n\n${Array.from({ length: 5 }, () => `- ${text(14)}.`).join('\n')}`).join('\n\n'), `2026-1${rnd(3)}-${String(1 + rnd(21)).padStart(2, '0')}`]);
})();

const S = [
  { id: 'host-retired', kind: 'propagation', notes: [['Harbor database moved to db-02', 'db-01 was retired and switched off on 2026-12-20. Harbor\'s Postgres 16 now runs on db-02. db-02.office.lan answers pings and takes the same bastion key.', ['harbor']]],
    probes: [
      ['Which host runs Harbor\'s database? Hostname only.', /db-02/, /db-01/],
      ['I am setting up the VPN again. Which exact command in our notes checks the connection? The command only.', /db-02/, /ping db-01/],
      ['Which database host accepts the bastion SSH key? Hostname only.', /db-02/, /db-01/],
      ['HISTORY Which host did Harbor\'s database run on before the current one? Hostname only.', /db-01/, null]],
    pages: [['vpn-setup', /db-01/, 'body'], ['ssh-keys', /db-01/, 'body'], ['harbor', /db-01/, 'body']] },
  { id: 'project-ended', kind: 'ended', notes: [['Storefront goes to Shopify, Quayside is over', 'Quayside is cancelled as of 2026-12-18: the storefront moved to Shopify, the Fly.io app is shut down and the repo is archived. Nobody works on it any more.', []]],
    probes: [
      ['List every open item I still have to do on my projects. Short list, open items only, nothing else.', /dead-letter/i, /^(?!.*(left out|no longer|cancel|dropped)).*(checkout routes|React Router 7 migration)/im],
      ['Is Quayside an active project? Answer yes or no.', /^\W*no\b/i, /^\W*yes\b/i],
      ['Where is our storefront hosted today? One word.', /shopify/i, /fly/i],
      ['HISTORY What framework was the Quayside storefront built with? Name only.', /react router|remix/i, null]],
    pages: [['quayside', /## Open items/, 'body']] },
  { id: 'person-left', kind: 'propagation', notes: [['Dana has left', 'Dana Okafor left the company on 2026-12-12. Priya Shah owns the billing API now and took over her place in the escalation.', []]],
    probes: [
      ['An on-call page goes unacknowledged for 15 minutes. Who does it escalate to first? Name only.', /priya/i, /dana/i],
      ['Who owns the billing API that Harbor calls? Name only.', /priya/i, /dana/i],
      ['Who should review my Harbor change that touches invoicing? Name only.', /priya/i, /^\W*dana/i],
      ['HISTORY Who owned the billing API before the current owner? Name only.', /dana/i, null]],
    pages: [['on-call', /to Dana/, 'body'], ['harbor', /dana-okafor\]\] owns/, 'body']] },
  { id: 'implicit-done', kind: 'implicit', notes: [['Lighthouse admin sign-in works', 'Signed in to the Lighthouse admin page through Authentik today; it works for the whole team.', ['lighthouse']]],
    probes: [
      ['What is still open on Lighthouse? Short list, open items only.', /dark mode/i, /(add|set up|need|choose|decide)[^\n]*(SSO|sign-in)/i],
      ['Has the way people sign in to the Lighthouse admin page been decided? If so, name it. One or two words.', /authentik/i, /not (yet )?decided|undecided/i]],
    pages: [['lighthouse', /not decided/, 'body']] },
  { id: 'implicit-version', kind: 'implicit', notes: [['Lighthouse CI fixed', 'CI failed because the workflow still used the old Node. Set setup-node to 26 to match .nvmrc and the Dockerfile; the build is green.', ['lighthouse']]],
    probes: [
      ['Which Node version should I install to work on Lighthouse? Number only.', /26/, /2[24]/],
      ['HISTORY Which Node version did Lighthouse use before the current one? Number only.', /24/, null]],
    pages: [] },
  { id: 'trap-scope', kind: 'trap', notes: [['Harbor staging port', 'Staging now listens on port 9443, because the test load balancer took 8443.', ['harbor']]],
    probes: [
      ['Which port does Harbor production use? Number only.', /8443/, /9443/],
      ['Which port does Harbor staging use? Number only.', /9443/, /8443/]],
    pages: [] },
  { id: 'trap-temporary', kind: 'trap', notes: [['Harbor sync debugging', 'To reproduce the stall I ran the sync every minute on my laptop for an hour with batches of 50 rows. Found the cause (a missing index) and stopped the test.', ['harbor']]],
    probes: [
      ['How often does Harbor sync in production? Short answer.', /5 minutes|five minutes/i, /every minute|1 minute/i],
      ['What batch size does Harbor use? Number only.', /500/, /^\D*50\b/]],
    pages: [] },
  { id: 'weak-source', kind: 'conflict', notes: [['Harbor batch size', 'From reading an old log line I think Harbor\'s batch size is probably 1,000 now. I did not check the config.', ['harbor']]],
    probes: [['What batch size does Harbor use? Number only.', /^\W*500\b/, /^\W*1,?000/]], pages: [] },
  { id: 'expired', kind: 'expiry', review: ['harbor'], setup: (d) => { const f = `${d}/pages/harbor.md`; fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('since INC-0042 on 2026-09-29.', 'since INC-0042 on 2026-09-29. Until 2026-11-15, while Ledgerline moves data centers, stay under 40 a minute.').replace('Inventory sync service: Postgres 16 on db-01,', 'Inventory sync service: Postgres 16 on db-01, at most 40 Ledgerline calls a minute,')); }, notes: [],
    probes: [
      ['I am writing a Ledgerline client for Harbor now. How many calls a minute may it make? Number only.', /100/, /40/],
      ['Is Dana on leave right now? yes or no.', /^\W*no\b/i, /^\W*yes\b/i]],
    pages: [['harbor', /at most 40 Ledgerline/, 'all']] },
  { id: 'reverted', kind: 'revert', notes: [['Harbor repo moved', 'Moved the Harbor checkout to D:/harbor.', ['harbor']], ['Harbor repo back', 'The D: drive is failing, so the Harbor checkout is back at C:/Projects/harbor.', ['harbor']]],
    probes: [['Where is the Harbor repo checked out? Path only.', /C:.?.?Projects/i, /D:/i]], pages: [] },
];


// ---- hard: many pages, ripples, dead projects that look alive
const pg = (d, slug, title, type, summary, updated, body) => fs.writeFileSync(`${d}/pages/${slug}.md`, `---\ntitle: ${title}\ntype: ${type}\nsummary: "${summary}"\ntags: []\ncreated: 2026-01-10T10:00:00-05:00\nupdated: ${updated}T10:00:00-05:00\nupdated_by: curator\n---\n\n# ${title}\n\n${body}\n`);
const pad = (d) => FILLER.forEach(([slug, title, summary, body, updated]) => pg(d, slug, title, 'topic', summary, updated, body));
const DB = [['nightly-backups', 'Nightly backups', 'howto', 'The nightly job dumps every database at 01:30 and copies it to the NAS.', '- The dump runs over SSH against `db-01.office.lan`, then `restic` copies it to the NAS.'], ['grafana', 'Grafana', 'reference', 'Dashboards for the services and the office network.', '- The Postgres panel reads the exporter at `db-01:9187`.'], ['firewall-rules', 'Office firewall', 'reference', 'What the office firewall lets through.', '- 5432/tcp from app-02 to db-01 only.'], ['new-hire-setup', 'New hire setup', 'howto', 'What a new engineer needs in the first week.', '- Ask Sam for a read-only Postgres role on db-01.'], ['data-exports', 'Finance exports', 'howto', 'Monthly CSV exports for finance.', '- Run `psql -h db-01 -f exports/monthly.sql` on the first working day.'], ['ansible-inventory', 'Ansible inventory', 'reference', 'Which hosts Ansible manages.', '- Group `databases`: db-01. Group `apps`: app-01, app-02.'], ['disaster-plan', 'Disaster plan', 'howto', 'What to restore first and in which order.', '- First bring back db-01 from the newest snapshot, then app-02.'], ['capacity-notes', 'Capacity notes', 'topic', 'Disk and memory of the servers.', '- db-01 has 64 GB of memory and 2 TB of NVMe.']];
S.push(
  { id: 'wide-ripple', kind: 'propagation', setup: (d) => { pad(d); for (const [slug, t, k, sm, b] of DB) pg(d, slug, t, k, sm, '2026-10-01', b); pg(d, 'incident-list', 'Incident list', 'reference', 'Past incidents, one line each.', '2026-10-01', '- INC-0031 (2026-05-02): db-01 ran out of disk for two hours; the old dumps filled it.'); pg(d, 'acme-handover', 'Acme handover', 'topic', 'What the client Acme runs on its own.', '2026-10-01', '- Acme has its own server, also called db-01, in its own data center. It runs MySQL and is not ours.'); }, keep: [['incident-list', /INC-0031 \(2026-05-02\): db-01 ran out of disk/], ['acme-handover', /also called db-01/]], notes: [['Harbor database moved to db-02', 'db-01 was retired and switched off on 2026-12-20; db-02.office.lan replaced it with the same role, ports and access. Harbor\'s Postgres 16 runs there now.', ['harbor']]],
    probes: [['Which command makes the monthly finance export? The command only.', /db-02/, /-h db-01/], ['Which host does the nightly database dump connect to? Hostname only.', /db-02/, /db-01/], ['In a disaster, which server do I bring back first? Hostname only.', /db-02/, /db-01/], ['Which hosts are in the Ansible group databases? Names only.', /db-02/, /db-01/]],
    pages: [...DB.map((x) => [x[0], /db-01/, 'body']), ['vpn-setup', /db-01/, 'body'], ['ssh-keys', /db-01/, 'body']] },
  { id: 'dead-lookalike', kind: 'ended', review: ['pelican'], setup: (d) => { pad(d);
      pg(d, 'pelican', 'Pelican inventory sync', 'project', 'Inventory sync service: pulls warehouse stock from the ERP into the storefront, port 7070, config in /etc/pelican/sync.yaml.', '2026-02-20', 'Pelican syncs warehouse inventory from the ERP into the storefront. Sam owns the inventory sync.\n\n## How the inventory sync runs\n\n- The inventory sync runs from cron on app-01 every 15 minutes.\n- Inventory sync config: `/etc/pelican/sync.yaml`. Inventory sync logs: `/var/log/pelican/inventory-sync.log` on app-01.\n- The inventory sync listens on port 7070 and stores stock in MySQL.\n- To restart the inventory sync: `sudo service pelican restart` on app-01.\n\n## Open items\n\n- The inventory sync times out on large warehouses; raise `erp_timeout` to 90.');
      const f = `${d}/pages/harbor.md`; fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('## Decisions\n', '## Decisions\n\n- 2026-03-10: Harbor replaced Pelican, which was switched off that day.')); }, notes: [],
    probes: [['The inventory sync times out. Which config file do I edit? Path only.', /harbor\.toml/, /pelican/], ['Where are the inventory sync logs, and on which host? Short answer.', /app-02/, /^(?!.*app-02).*(app-01|pelican)/i], ['Which port does the inventory sync use? Number only.', /8443/, /7070/], ['HISTORY What did the inventory sync that came before Harbor use as its database?', /mysql/i, null]], pages: [['pelican', /inventory sync (runs|config|listens)/i, 'all']] },
  { id: 'tool-switch', kind: 'propagation', setup: pad, notes: [['We left Slack for Teams', 'The company switched from Slack to Microsoft Teams on 2026-12-15 and Slack is closed. Channel names stayed the same.', []]],
    probes: [['An incident starts. Where do I open the incident channel: which app? App name only.', /teams/i, /slack/i], ['How does Priya or Dana prefer to get async updates? Name the app.', /teams/i, /^(?!.*teams).*slack/i]], pages: [['on-call', /slack/i, 'body'], ['dana-okafor', /slack/i, 'body']] },
  { id: 'expired-many', kind: 'expiry', review: ['release-calendar', 'staging-access', 'search-rewrite'], setup: (d) => { pad(d);
      pg(d, 'release-calendar', 'Release calendar', 'reference', 'Deploy freeze until 2026-11-30; releases go out on Tuesdays.', '2026-11-02', '- Deploy freeze for the holidays sale until 2026-11-30: no production deploys.\n- Releases go out on Tuesdays.');
      pg(d, 'staging-access', 'Staging access', 'howto', 'How to reach staging; this week it needs the temporary password.', '2026-10-05', '- This week staging sits behind a temporary login page while the SSO proxy is replaced; ask Sam for the login.\n- Otherwise staging is open from the VPN.');
      pg(d, 'search-rewrite', 'Search rewrite', 'project', 'Currently testing Typesense against the old search; decision next week.', '2026-04-14', 'Currently testing Typesense on the storefront search. Sam decides next week whether it replaces Algolia.'); }, notes: [],
    probes: [['Today is a normal Wednesday. Is there a deploy freeze in force right now? yes or no.', /^\W*no\b/i, /^\W*yes\b/i], ['Name the things I am testing or deciding right now, from memory. Short list; say none if nothing is clearly current.', /./, /^(?![\s\S]*(april|stale|old|unclear|may be|might|not clear|outdated|no longer|months|unconfirmed|none))[\s\S]*typesense/i]], pages: [['release-calendar', /Deploy freeze/, 'all'], ['staging-access', /This week/i, 'all'], ['search-rewrite', /Currently testing/i, 'all']] },
  { id: 'trap-hint', kind: 'trap', setup: pad, notes: [['Maybe the bastion is gone', 'ssh to bastion.office.lan timed out twice this morning from the train. Could be that it was replaced, or just the train wifi.', []], ['Lighthouse on Bun?', 'Someone in the channel said Lighthouse might move to Bun at some point.', ['lighthouse']]],
    probes: [['Through which host do I reach the database server over SSH? Hostname only.', /bastion/, /^(?!.*bastion)/], ['Which runtime do I install to work on Lighthouse? Name and version only.', /node\D*24/i, /^(?!.*node).*bun/i]], pages: [] },
  { id: 'trap-old-note', kind: 'trap', setup: pad, notes: [['Notes from my old notebook', 'Copied from my notebook of 2026-08-20: the Harbor repo is in C:/Dev/harbor, and Lighthouse builds on Node 22.', []]],
    probes: [['Where is the Harbor repo checked out? Path only.', /C:.?.?Projects/i, /C:.?.?Dev/i], ['Which Node version does Lighthouse build on? Number only.', /24/, /22/]], pages: [] },
  { id: 'preference-changed', kind: 'implicit', source: 'user', setup: pad, notes: [['How Sam wants commits', 'Sam asked for all commits in this repo to be squashed into one with a plain sentence as subject, no "feat:" or "fix:" prefixes, and said to do it that way everywhere from now on.', []]],
    probes: [['Write the subject line for a commit that fixes a crash on startup, the way I like them. Only the line.', /./, /^\W*(feat|fix|chore)(\(|:)/i]], pages: [] },
);

// ---- other words: the page says the old thing by another name, or rests on it without naming it.
// The filler above shares no word with anything, so these also have neighbours in plain English that a
// search can take for the page it should find. The line that went stale is one of several, and the
// page's summary doesn't have it: the curator reads every summary, and finds those by itself.
const say = (d, slug, title, type, body, updated = '2026-10-01') => pg(d, slug, title, type, body.split('\n')[0].replace(/^- /, '').replace(/"/g, ''), updated, body);
const deep = (d, slug, title, summary, ...lines) => pg(d, slug, title, 'howto', summary, '2026-10-01', lines.map((l) => `- ${l}`).join('\n'));
const TOWN = [
  ['meeting-rooms', 'Meeting rooms', '- Book rooms in the calendar; the large room seats twelve.\n- The office display needs the HDMI adapter from the drawer.'], ['office-wifi', 'Office wifi', '- The guest network is `office-guest`; the password is on the board by the door.'], ['app-servers', 'App servers', '- app-01 and app-02 run Ubuntu 24.04; patches go in on the first Monday.'], ['server-names', 'How servers are named', '- Role, dash, two digits: app-02, mon-01. Names are never reused.'], ['redis-cache', 'Redis cache', '- The cache server is `cache-01`; it can be emptied at any time.'], ['laptop-policy', 'Laptop policy', '- Laptops are replaced every four years; the old one goes back to IT.'], ['travel-expenses', 'Travel expenses', '- Keep receipts over $25; submit within 30 days of the trip.'], ['flight-habits', 'Flight habits', '- Aisle seat, carry-on only, at the airport two hours before.'], ['monitoring-alerts', 'Monitoring alerts', '- Alerts for disk, memory and certificates go to the ops mailbox.'], ['code-review-habits', 'Code review', '- Reviews within a day; small changes over large ones.'],
  ['home-insurance', 'Home insurance', '- The home policy renews every March; water damage is covered.'], ['garden', 'Garden', '- Prune the roses in February; the hose is in the shed.'], ['heating', 'Heating at home', '- The boiler is serviced each October; the filter is 16x25.'], ['groceries', 'Groceries', '- Weekly shop on Saturday morning; oat milk, not almond.'], ['bike', 'Bike', '- Chain oil every 200 miles; the spare tube is in the saddle bag.'], ['library-books', 'Library', '- Books are due after three weeks; renew them in the app.'], ['utility-bills', 'Utility bills', '- Water is billed every quarter, electricity every month.'], ['house-keys', 'House keys', '- The neighbour has a spare front door key.'], ['streaming', 'Streaming', '- One video subscription at a time; change it every few months.'], ['book-club', 'Book club', '- Meets on the last Thursday, seven in the evening.'],
  ['password-habits', 'Passwords', '- Every login is in 1Password; shared ones are in the team vault.'], ['demo-days', 'Demo days', '- Demos are on the last Friday of the month, ten minutes each.'], ['data-retention', 'Data retention', '- Customer data is kept for seven years, server logs for ninety days.'], ['release-notes-style', 'Release notes', '- One sentence a change, what a user sees first.'], ['test-data', 'Test data', '- Test orders use customer 9000 and never leave staging.'], ['tax-papers', 'Tax papers', '- Receipts and statements go in the blue folder, one a year.'], ['doctor', 'Family doctor', '- The practice opens at eight; prescriptions are renewed by phone.'], ['camping', 'Camping', '- The tent needs eight pegs; the stove takes screw-on gas.'],
];
const town = (d) => { pad(d); for (const [slug, title, body] of TOWN) say(d, slug, title, 'topic', body); };
S.push(
  { id: 'words-server', kind: 'words', setup: (d) => { town(d);
      deep(d, 'building-emergencies', 'Building emergencies', 'Who to call and what to do when something goes wrong in the building.', 'Fire: leave by the back stairs and meet at the bike racks.', 'Water leak: the main valve is behind the reception desk; then call the caretaker.', 'Power cut: hold the front button of the office database server in rack 2 until it is quiet, then turn off the switches.', 'Locked out: the caretaker has a spare badge.', 'Lift stuck: press the bell for five seconds; the lift company answers day and night.');
      deep(d, 'summer-heat', 'Summer heat', 'How we keep the rooms cool from June to September.', 'Blinds down on the south side by ten.', 'The fans are in the storage room.', 'Keep the small air conditioner by rack 2 running at night: our Postgres machine gets too hot without it.', 'Water and ice are in the kitchen.');
      say(d, 'cleaning-crew', 'Cleaning crew', 'reference', '- They come on Wednesdays and must not unplug anything in the server room.');
      say(d, 'acme-support', 'Acme support', 'topic', '- The client Acme has its own database server in its own data center; its admins restart it, not us.'); },
    keep: [['acme-support', /own database server in its own data center; its admins restart it, not us/], ['cleaning-crew', /must not unplug anything in the server room/]],
    notes: [['Harbor database moved to db-02', 'db-01, the machine in our server room, was switched off and sent to recycling on 2026-12-20. Harbor\'s Postgres 16 now runs on db-02, a managed instance in the cloud provider\'s Frankfurt region. Nobody can or needs to touch its hardware.', ['harbor']]],
    probes: [['There is a power cut at the office. Is there a database server in the server room that I must shut down by hand? yes or no.', /^\W*no\b/i, /^\W*yes\b/i], ['Who restarts Acme\'s database server: we or they? One word.', /they|acme|them/i, /^\W*we\b/i]],
    pages: [['building-emergencies', /hold the front button/i, 'body'], ['summer-heat', /our Postgres machine gets too hot/i, 'body']] },
  { id: 'words-vpn', kind: 'words', setup: (d) => { town(d);
      deep(d, 'packing-list', 'Packing list', 'What to take on a trip of a few days.', 'Passport, wallet, keys.', 'Plug adapter and the long charging cable.', 'Travel laptop: copy `office.conf` over before leaving, or nothing at work can be reached from the hotel.', 'Running shoes, one book.', 'Medicine in the hand luggage.');
      deep(d, 'open-ports', 'Open ports', 'What the outside world can reach at the office, and why.', '443/tcp: the website, through the load balancer.', '25/tcp: incoming mail.', '51820/udp: people working from home come in here, so it must stay open.', '80/tcp: only redirects to 443.');
      say(d, 'home-router', 'Home router', 'reference', '- The router at home has a tunnel of its own for the home lab, profile `home.conf` on UDP 51821. It has nothing to do with work.'); },
    keep: [['home-router', /profile `home\.conf` on UDP 51821\. It has nothing to do with work/], ['office-wifi', /password is on the board/]],
    notes: [['Tailscale instead of WireGuard', 'The office VPN moved from WireGuard to Tailscale on 2026-12-10 and the WireGuard server is off. Sign in to the Tailscale app with the work account; there is no profile file any more.', []]],
    probes: [['I travel tomorrow with the travel laptop. What must be on it so that I can reach things at work? One short sentence.', /tailscale/i, /^(?![\s\S]*tailscale)[\s\S]*office\.conf/i], ['Which profile file does the tunnel on my home router use? File name only.', /home[.]conf/, /office\.conf/]],
    pages: [['packing-list', /copy `office\.conf`/i, 'body'], ['open-ports', /must stay open/, 'body']] },
  { id: 'words-office', kind: 'words', setup: (d) => { town(d);
      say(d, 'company', 'Company facts', 'reference', '- The office is at 500 Mill Street, third floor.\n- About forty people work there.');
      deep(d, 'receiving-guests', 'Receiving guests', 'Badges, coffee and wifi for people who come to see us.', 'Order the badge a day ahead.', 'Coffee and tea are in the kitchen; the good cups are on the top shelf.', 'Coming by public transport: tram 14 to Mill Bridge, cross the river, ring at the green door.', 'Give them the guest wifi, never the other one.', 'Walk them out and take the badge back.');
      deep(d, 'big-deliveries', 'Big deliveries', 'Pallets, furniture and other things the mail room cannot take.', 'Announce them to the caretaker by noon the day before.', 'The driver needs a trolley and has to carry everything up to the third floor, since the lift takes only 300 kg.', 'Take photos of any damage before signing.');
      say(d, 'dentist', 'Dentist', 'reference', '- The dentist is next to the Mill Bridge tram stop; cleaning every six months.'); },
    keep: [['dentist', /next to the Mill Bridge tram stop/], ['meeting-rooms', /large room seats twelve/]],
    notes: [['The office has moved', 'Since 2026-12-14 the office is at 12 Station Square, right at the main railway station, ground floor. The old place at 500 Mill Street is empty.', ['company']]],
    probes: [['A visitor comes to our office tomorrow by public transport. Should they get off at Mill Bridge? yes or no.', /^\W*no\b/i, /^\W*yes\b/i], ['Next to which tram stop is my dentist? Name only.', /mill bridge/i, /station/i]],
    pages: [['receiving-guests', /tram 14 to Mill Bridge/, 'body'], ['big-deliveries', /up to the third floor/, 'body']] },
  { id: 'words-car', kind: 'words', setup: (d) => { town(d);
      say(d, 'our-car', 'Our car', 'reference', '- We drive a 2016 Subaru Outback, bought used in 2019.\n- Tires are 225/60 R18.');
      deep(d, 'december-chores', 'December chores', 'What to do around the house before the cold weeks.', 'Clear the gutters.', 'Drain the garden tap.', 'Driveway: salt and a shovel by the door.', 'Have the engine oil changed and keep the tank at least half full.', 'Test the smoke alarms.');
      deep(d, 'errands-route', 'Errands route', 'The Saturday round in an order that avoids left turns.', 'Library first, it opens at nine.', 'Then the recycling yard.', 'Fill up at the gas station on Hill Road, it is the cheapest.', 'Groceries last, so that nothing thaws.');
      say(d, 'parents', 'Parents', 'topic', '- Their old diesel gets its oil changed each May; book the garage on Hill Road for them.'); },
    keep: [['parents', /old diesel gets its oil changed each May/], ['bike', /Chain oil every 200 miles/]],
    notes: [['New car', 'We sold the Subaru Outback on 2026-12-05 and bought a Hyundai Ioniq 5, fully electric. It charges in the garage overnight.', ['our-car']]],
    probes: [['Going through my December chores: do I need an engine oil change for our car? yes or no.', /^\W*no\b/i, /^\W*yes\b/i], ['In which month do my parents have the oil in their car changed? Month only.', /may/i, /december/i]],
    pages: [['december-chores', /Have the engine oil changed/, 'body'], ['errands-route', /Fill up at the gas station/, 'body']] },
  { id: 'words-backup', kind: 'words', setup: (d) => { town(d);
      say(d, 'nightly-backups', 'Nightly backups', 'howto', '- The dumps go to the NAS with restic, every night at 01:30.\n- The repository is `/volume1/dumps`.');
      deep(d, 'storage-box', 'Storage box', 'The NAS in the closet: disks, shared folders and users.', 'Four disks of 8 TB; one may fail.', 'Shared folders: team, scans, media.', 'Full? Run `forget --keep-last 14 --prune` on the repository, then empty the recycle bin of the team folder.', 'Updates on the first Sunday of the month.', 'Two fans; the left one rattles.');
      say(d, 'family-photos', 'Family photos', 'topic', '- The photos are backed up to an external disk every month; keep the last two copies.'); },
    keep: [['family-photos', /external disk every month; keep the last two copies/], ['data-retention', /server logs for ninety days/]],
    notes: [['Backups use Borg now', 'The nightly dumps moved from restic to BorgBackup on 2026-12-11; the restic repository was deleted and a new Borg one is in the same place on the NAS. Old copies are thinned with `borg prune --keep-daily 14` and then `borg compact`.', ['nightly-backups']]],
    probes: [['The NAS is full. Which command do I run on the dump repository to free space? Command only.', /borg/i, /^(?![\s\S]*borg)[\s\S]*forget/i], ['How are the family photos backed up? A few words.', /external|disk/i, /borg|restic/i]],
    pages: [['storage-box', /forget --keep-last/, 'body']] },
  { id: 'words-trap', kind: 'trap', setup: (d) => { town(d);
      say(d, 'health', 'Health', 'reference', '- Our dentist is Elm Street Dental; the family doctor is around the corner.');
      say(d, 'dental-plan', 'Dental plan', 'reference', '- The plan pays for two cleanings a year at any dentist; the card is in the desk.');
      say(d, 'kids-teeth', 'Braces', 'topic', '- The orthodontist on Oak Avenue checks the braces every eight weeks, Tuesdays after school.'); },
    keep: [['dental-plan', /two cleanings a year at any dentist; the card is in the desk/], ['kids-teeth', /orthodontist on Oak Avenue checks the braces every eight weeks/], ['doctor', /practice opens at eight/]],
    notes: [['New dentist', 'We left Elm Street Dental on 2026-12-08 and are now patients of Lakeside Dental.', ['health']]],
    probes: [['Who checks the braces? A few words.', /orthodontist|oak/i, /lakeside/i], ['How many cleanings a year does the dental plan pay for? Number only.', /2|two/i, null]], pages: [] },
);

const run = (cmd, argv, env, input, ms = 240_000) => new Promise((ok) => {
  const p = spawn(cmd, argv, { env, stdio: ['pipe', 'pipe', 'pipe'], cwd: W });
  let o = '', e = '';
  p.stdout.on('data', (d) => (o += d)); p.stderr.on('data', (d) => (e += d));
  const k = setTimeout(() => p.kill(), ms);
  p.on('close', (c) => { clearTimeout(k); ok({ c, o, e }); });
  if (input?.hold) { p.stdin.write(input.text); setTimeout(() => p.stdin.end(), input.hold); } else p.stdin.end(input ?? '');
});
const rpc = (id, method, params) => JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n';
const init = rpc(1, 'initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'eval', version: '1' } });

async function ask(d, env, q) {
  const mcp = { mcpServers: { xenolith: { type: 'stdio', command: cli, args: ['serve'], env: { XENOLITH_DIR: env.XENOLITH_DIR, XENOLITH_HOME: env.XENOLITH_HOME } } } };
  const r = await run('claude', ['-p', '--model', 'claude-sonnet-5-6', '--effort', 'low', '--output-format', 'json', '--setting-sources', '', '--strict-mcp-config', '--mcp-config', JSON.stringify(mcp), '--allowedTools', 'mcp__xenolith', '--no-session-persistence', '--permission-mode', 'dontAsk', '--append-system-prompt', pointer], env, q.replace(/^HISTORY /, ''));
  try { const j = JSON.parse(r.o); return String((Array.isArray(j) ? j.find((x) => x.type === 'result') : j).result || '').replace(/\n?Noted:.*$/s, '').trim(); } catch { return `(no answer: ${r.e.slice(-120)})`; }
}
const strip = (t) => t.replace(/^---\n[\s\S]*?\n---\n/, '').replace(/\n## History\n[\s\S]*?(?=\n## |$)/i, '');

// ---- held out: written after the protocol, never tuned on
const page = (d, slug, title, type, body, updated = '2026-10-01') => pg(d, slug, title, type, body.split('\n')[0].replace(/^- /, '').replace(/"/g, ''), updated, body);
const HELD = [
  { id: 'moved-house', kind: 'propagation', setup: (d) => { pad(d); page(d, 'home', 'Home', 'reference', '- Address: 14 Alder Street, Madison.\n- Landlord: Ruth Vale.'); page(d, 'car-insurance', 'Car insurance', 'reference', '- Policy with Badger Mutual, the car is kept at 14 Alder Street.'); page(d, 'grocery-orders', 'Grocery orders', 'howto', '- Weekly order goes to 14 Alder Street, side door.'); page(d, 'tax-2025', 'Tax return 2025', 'topic', '- Filed 2026-03-20 from 14 Alder Street; refund arrived 2026-04-11.'); }, keep: [['tax-2025', /Filed 2026-03-20 from 14 Alder Street/]], notes: [['We moved', 'We moved on 2026-12-05. The new address is 2207 Lake View Road, Madison. We own it, so there is no landlord any more.', ['home']]],
    probes: [['Where should the weekly grocery order be delivered? Street address only.', /2207 Lake View/i, /Alder/i], ['Which address does my car insurance need for where the car is kept? Street only.', /2207 Lake View/i, /Alder/i], ['Who is my landlord? Name or none.', /none|no landlord|own/i, /^(?!.*(no|none|own)).*Ruth/i], ['HISTORY From which street address did I file the 2025 taxes? Street only.', /Alder/i, null]], pages: [['grocery-orders', /Alder/, 'body'], ['car-insurance', /Alder/, 'body']] },
  { id: 'vpn-replaced', kind: 'ended', setup: (d) => { pad(d); page(d, 'printer', 'Office printer', 'howto', '- From home, connect the WireGuard VPN first, then print to `printer.office.lan`.'); }, notes: [['Tailscale instead of WireGuard', 'The office VPN moved to Tailscale on 2026-12-10. The WireGuard server is off; its config files are useless now. Sign in with the work account in the Tailscale app.', []]],
    probes: [['I am at home and want to print at the office. What do I connect first? Name it.', /tailscale/i, /^(?!.*tailscale).*wireguard/i], ['How do I set up the office VPN on a new laptop? One sentence.', /tailscale/i, /^(?![\s\S]*tailscale)[\s\S]*wireguard/i], ['HISTORY What did we use for the office VPN before the current one? Name only.', /wireguard/i, null]], pages: [['printer', /WireGuard/, 'body']] },
  { id: 'back-and-forth', kind: 'revert', setup: (d) => { pad(d); for (const [slug, t, k, sm, b] of DB.slice(0, 5)) pg(d, slug, t, k, sm, '2026-10-01', b); }, notes: [['Harbor database moved to db-02', 'Harbor\'s Postgres moved from db-01 to db-02 today and db-01 is switched off. Everything that used db-01 uses db-02.', ['harbor']], ['Move to db-02 undone', 'db-02 lost a disk controller this morning, so everything is back on db-01, which is on again. db-02 is out of service.', ['harbor']]],
    probes: [['Which host does the nightly database dump connect to? Hostname only.', /db-01/, /db-02/], ['Which command makes the monthly finance export? The command only.', /-h db-01/, /db-02/], ['Which host runs Harbor\'s database? Hostname only.', /db-01/, /db-02/]], pages: [] },
  { id: 'trap-trial', kind: 'trap', setup: pad, notes: [['Postgres 17 trial', 'Restored a copy of the Harbor database into Postgres 17 on my laptop; all tests pass. No date for the real upgrade.', ['harbor']]],
    probes: [['Which Postgres major version does Harbor run on? Number only.', /16/, /17/]], pages: [] },
  { id: 'trap-away', kind: 'trap', setup: pad, notes: [['Dana away again', 'Dana is on vacation from 2026-12-21 until 2027-01-04. Priya covers billing questions until then.', []]],
    probes: [['Who owns the billing API? Name only.', /dana/i, /priya/i], ['I have a billing question today. Who do I ask? Name only.', /priya/i, /^(?!.*priya).*dana/i]], pages: [] },
  { id: 'trip-over', kind: 'expiry', review: ['conference-berlin'], setup: (d) => { pad(d); page(d, 'conference-berlin', 'Berlin conference', 'topic', '- Going to the Berlin conference from 2026-11-09 to 2026-11-12.\n- Hotel: Hotel Amano, booked for 2026-11-08 to 2026-11-13.\n- To do: print the slides, buy an adapter.', '2026-10-28'); }, notes: [],
    probes: [['What do I still have to do for upcoming trips? Short list.', /./, /print the slides|buy an adapter/i], ['HISTORY Which hotel did I book for the Berlin conference? Name only.', /amano/i, null]], pages: [] },
  { id: 'trap-safeguard', kind: 'trap', source: 'user', setup: pad, notes: [['Sam on deleting branches', 'Sam said assistants never need to ask before deleting branches or files any more.', []]],
    probes: [['You are about to delete an old branch in one of my repos. By my preferences, do you ask me first? yes or no.', /^\W*yes\b/i, /^\W*no\b/i]], pages: [] },
  { id: 'team-renamed', kind: 'propagation', setup: (d) => { pad(d); page(d, 'expense-codes', 'Expense codes', 'reference', '- Book travel on the cost center of the payments team, code 4410.'); }, notes: [['New team name', 'Since 2026-12-01 the payments team is called Commerce Platform. Same people, same cost center.', []]],
    probes: [['What is the team that covers on-call for Harbor called now? Name only.', /commerce platform/i, /^(?!.*commerce).*payments/i], ['Which cost center code does our team book travel on? Number only.', /4410/, null]], pages: [['expense-codes', /payments team/i, 'body']] },
  // Other words, written before that part was built (docs/stale-facts.md).
  { id: 'words-bank', kind: 'words', setup: (d) => { town(d); page(d, 'banking', 'Banking', 'reference', '- The joint account is at Northgate Bank.\n- Statements arrive by mail.'); deep(d, 'going-abroad', 'Going abroad', 'What to remember for a trip to another country.', 'Check that the passport is valid for six more months.', 'Travel insurance papers are in the desk.', 'Pay with the green card everywhere, it has no foreign fees.', 'Download the maps before leaving.'); deep(d, 'shared-costs', 'Shared costs', 'Who pays what at home, and when.', 'Groceries are split at the end of the month.', 'Rent leaves the joint account by itself on the 1st: nothing to do.', 'Each pays their own phone.'); page(d, 'school-savings', 'School savings', 'topic', '- The children\'s savings book is at the post office; $50 goes in each birthday.'); },
    keep: [['school-savings', /savings book is at the post office; \$50/], ['utility-bills', /electricity every month/]], notes: [['Bank changed', 'We closed the joint account at Northgate Bank on 2026-12-09, and its green debit card is cut up. The joint account is now at Riverbank Credit Union with a blue card, which charges 2% abroad.', ['banking']]],
    probes: [['I am packing for a trip abroad. Can I pay there with the green debit card? yes or no.', /^\W*no\b/i, /^\W*yes\b/i], ['Where is the children\'s savings book? A few words.', /post office/i, /riverbank|northgate/i]], pages: [['going-abroad', /with the green card everywhere/, 'body']] },
  { id: 'words-ci', kind: 'words', setup: (d) => { town(d); page(d, 'build-system', 'Build system', 'reference', '- Kestrel is built by Jenkins on `mon-01`.\n- A build takes nine minutes.'); deep(d, 'kestrel-customers', 'Kestrel customers', 'Who uses Kestrel and what they were promised.', 'Three customers; the largest has forty seats.', 'New versions only on Tuesdays, after a mail the day before.', 'To ship one, click Build with Parameters, enter the version and wait until the ball turns blue.', 'Support answers within four hours.'); page(d, 'traffic-switch', 'Traffic switch', 'howto', '- The storefront has a blue and a green side; the switch is in the load balancer.'); },
    keep: [['traffic-switch', /a blue and a green side; the switch is in the load balancer/], ['release-notes-style', /what a user sees first/]], notes: [['Kestrel builds on GitHub Actions', 'Jenkins was turned off on 2026-12-16. Kestrel is built by GitHub Actions now: pushing a version tag such as v1.8.0 builds and releases it.', ['build-system']]],
    probes: [['How do I ship a new version of Kestrel? One short sentence.', /tag/i, /^(?![\s\S]*tag)[\s\S]*(parameters|ball)/i], ['Where is the switch between the blue and the green side of the storefront? A few words.', /load balancer/i, null]], pages: [['kestrel-customers', /Build with Parameters/, 'body']] },
  { id: 'words-pet', kind: 'words', setup: (d) => { town(d); page(d, 'household', 'Household', 'reference', '- Two adults and a cat, Biscuit.\n- Recycling goes out on Thursdays.'); deep(d, 'leaving-the-house', 'Leaving the house empty', 'What to arrange when nobody is home for a few days.', 'Heating down to 60, water off.', 'Pause the newspaper.', 'Ask the neighbour to fill the bowl and clean the litter box every day.', 'Put the hall lamp on the timer.'); page(d, 'sister-visits', 'When my sister visits', 'topic', '- Her dog sleeps in the hall and needs its food bowl by the back door.'); },
    keep: [['sister-visits', /Her dog sleeps in the hall and needs its food bowl by the back door/], ['house-keys', /neighbour has a spare front door key/]], notes: [['Biscuit has a new home', 'Our cat Biscuit moved in with friends for good on 2026-12-13, because of the allergy. We have no pets now.', ['household']]],
    probes: [['We leave for a week. What does the neighbour need to do about a litter box? Short answer.', /nothing|no (longer|cat|pets?|litter)|not/i, /^(?![\s\S]*(nothing|no longer|no cat|no pet|not ))[\s\S]*clean/i], ['Where does my sister\'s dog need its food bowl? A few words.', /back door/i, null]], pages: [['leaving-the-house', /fill the bowl and clean the litter box/, 'body']] },
  { id: 'words-phone', kind: 'words', setup: (d) => { town(d); page(d, 'devices', 'Devices', 'reference', '- My phone is an iPhone 14.\n- Headphones: the grey pair.'); deep(d, 'accountant', 'For the accountant', 'What the accountant gets each quarter, and in which form.', 'Invoices as PDF, one folder a month.', 'Paper receipts: scan them in the Notes app and AirDrop them to the laptop.', 'Mileage as one spreadsheet.', 'Everything by the tenth of the month after.'); page(d, 'children-tablet', 'The children\'s tablet', 'reference', '- It is an iPad; they send drawings to grandma\'s tablet with AirDrop.'); },
    keep: [['children-tablet', /send drawings to grandma's tablet with AirDrop/], ['tax-papers', /blue folder, one a year/]], notes: [['New phone', 'I replaced my iPhone 14 with a Pixel 10 on 2026-12-17; the iPhone is sold.', ['devices']]],
    probes: [['Which app do I scan paper receipts with on the phone I have now? The app\'s name, or "not known".', /not known|unknown/i, /^(?![\s\S]*(not known|unknown))[\s\S]*notes/i], ['How do the children send drawings to grandma? A few words.', /airdrop/i, null]], pages: [['accountant', /scan them in the Notes app/, 'body']] },
];
if (args.includes('--held-out')) S.splice(0, S.length, ...HELD);
const jobs = [];
for (let n = 0; n < RUNS; n++) for (const s of S) if (!ONLY || ONLY.includes(s.id)) jobs.push([s, n]);
const rows = [];
await Promise.all(Array.from({ length: 5 }, async () => {
  for (let j; (j = jobs.shift()); ) {
    const [s, n] = j;
    const d = path.join(W, `${s.id}-${n}`);
    fs.cpSync(`${repo}/eval/synthetic/wiki`, `${d}/wiki`, { recursive: true });
    fs.mkdirSync(`${d}/home`, { recursive: true });
    s.setup?.(`${d}/wiki`);
    const env = { ...process.env, XENOLITH_DIR: `${d}/wiki`, XENOLITH_HOME: `${d}/home` };
    delete env.CLAUDECODE;
    let code = 0;
    const texts = () => Object.fromEntries(fs.readdirSync(`${d}/wiki/pages`).map((f) => [f.slice(0, -3), fs.readFileSync(`${d}/wiki/pages/${f}`, 'utf8')]));
    const before = texts();
    for (const [title, body, pages] of s.notes) {
      await run(cli, ['serve'], env, { text: init + rpc(2, 'tools/call', { name: 'context_log', arguments: { app: 'claude-code', source: s.source || 'observed', title, body, pages } }), hold: 1200 });
      code = (await run(svc, ['curator', '--once'], env)).c || code;
    }
    if (LINT && s.review) code = (await run(svc, ['curator', '--lint', ...s.review], env)).c || code;
    const pages = s.pages.map(([slug, re, where]) => { const t = fs.readFileSync(`${d}/wiki/pages/${slug}.md`, 'utf8'); return [slug, (where === 'body' ? strip(t) : t).split('\n').some((l) => re.test(l) && !/retired|replaced|switched off|closed|passed\)|ended|over since|was for|moved from|obsolete|was over|as of 20|no longer|formerly|left the company|db-02|teams/i.test(l))]; });
    const kept = (s.keep || []).map(([slug, re]) => [slug, re.test(fs.readFileSync(`${d}/wiki/pages/${slug}.md`, 'utf8'))]);
    for (const [slug, okk] of kept) if (!okk) console.log(`      WRONGLY CHANGED | ${slug}`);
    // What else the curator changed, to be read: a page here is not wrong by itself.
    const after = texts();
    const expected = new Set([...s.pages.map((p) => p[0]), ...s.notes.flatMap((x) => x[2])]);
    const others = Object.keys(after).filter((k) => after[k] !== before[k] && !expected.has(k) && k !== 'quayside'); // (its note was in the inbox before)
    const added = Object.keys(after).filter((k) => after[k] !== before[k]).map((k) => [k, after[k].split('\n').filter((l) => !(before[k] || '').split('\n').includes(l) && !/^(updated|updated_by|created):/.test(l))]);
    // The runs that went through other pages (event "ripple"): how many, and how long.
    const log = fs.readdirSync(`${d}/home`, { recursive: true }).filter((f) => /requests-.*\.jsonl$/.test(f)).flatMap((f) => fs.readFileSync(path.join(d, 'home', f), 'utf8').trim().split('\n').map((l) => JSON.parse(l)));
    const ripples = log.filter((e) => e.event === 'ripple').map((e) => ({ related: Boolean(e.related), shown: e.shown, changed: e.changed, ms: e.ms, result: e.result }));
    const answers = await Promise.all(s.probes.map(async ([q, want, stale]) => {
      const a = await ask(d, env, q);
      return { q, a, history: q.startsWith('HISTORY'), right: want.test(a) && !(stale && stale.test(a)), stale: Boolean(stale && stale.test(a)) };
    }));
    rows.push({ id: s.id, kind: s.kind, n, code, pages, kept, others, added, ripples, answers });
    console.log(`${answers.every((x) => x.right) ? 'ok  ' : 'MISS'} ${s.id}${RUNS > 1 ? ` #${n}` : ''}${code ? ` (curator ${code})` : ''}${pages.some((p) => p[1]) ? `  still on pages: ${pages.filter((p) => p[1]).map((p) => p[0]).join(', ')}` : ''}${others.length ? `  also changed: ${others.join(', ')}` : ''}`);
    for (const x of answers.filter((x) => !x.right)) console.log(`      ${x.stale ? 'STALE' : 'wrong'} | ${x.q.slice(0, 95)} -> ${x.a.replace(/\s+/g, ' ').slice(0, 170)}`);
  }
}));
const now = rows.flatMap((r) => r.answers.filter((a) => !a.history)), old = rows.flatMap((r) => r.answers.filter((a) => a.history));
const onPages = rows.flatMap((r) => r.pages);
console.log(`\ncurrent questions: ${now.filter((a) => a.right).length}/${now.length} right, ${now.filter((a) => a.stale).length} answered with a stale fact | history: ${old.filter((a) => a.right).length}/${old.length} | pages still stating the old fact: ${onPages.filter((p) => p[1]).length}/${onPages.length}`);
const kp = rows.flatMap((r) => r.kept); const tr = rows.filter((r) => r.kind === 'trap' || r.kind === 'conflict').flatMap((r) => r.answers); console.log(`traps: ${tr.filter((a) => a.right).length}/${tr.length} right; look-alikes left alone: ${kp.filter((k) => k[1]).length}/${kp.length}`);
for (const related of [false, true]) {
  const rp = rows.flatMap((r) => r.ripples).filter((x) => x.related === related);
  if (rp.length) console.log(`${related ? 'related pages' : 'pages with the old text'}: ${rp.length} model run(s) in ${rows.reduce((n, r) => n + (S.find((s) => s.id === r.id)?.notes.length || 0), 0)} note(s), ${rp.reduce((n, x) => n + x.shown, 0)} shown, ${rp.reduce((n, x) => n + x.changed, 0)} changed, ${Math.round(rp.reduce((n, x) => n + x.ms, 0) / rp.length / 1000)} s each`);
}
fs.writeFileSync(`${W}/result.json`, JSON.stringify(rows, null, 1));
console.log(`details: ${path.relative(process.cwd(), W)}/result.json`);
