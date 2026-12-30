# Connect a remote client

Pairing commands require Xenolith 2.6.0 or later. The release
archives for 2.5.0 support [manual setup](#manual-setup-and-server-configuration).

For Git projects with subagents, use [automatic project access](projects.md).
To open the UI, follow [browser pairing](access.md#pair-a-browser).

## Recovering a remote connection

The standard `xenolith remote serve` client retries a temporary connection
failure once during startup or a read. A write with an uncertain outcome
is never retried automatically. Check the inbox before saving it again.
An HTTP 401 indicates a rejected app credential. A timeout alone does
not mean you need a new grant. If the host cannot launch the client,
restore the host first, then reconnect the integration.

## Host without a proxy

If you only want to open the library on the computer where Xenolith runs,
[pair a local browser](access.md#pair-a-browser). No network setup is needed.

For another device, choose an address on your private network and a DNS
name that resolves to it. You need a certificate chain for that name
that the other device trusts, plus its matching private key. Keep both
files outside the release folder. Restrict the key to the owner and the
service account. On Windows, grant `NT SERVICE\Xenolith` read access to
the files if it doesn't already have access.

Run the installer from an extracted release on the host. Substitute your
own hostname, interface address, port and PEM paths.

**Linux**

```sh
./xenolith install --https memory.example --listen 192.0.2.10:8443 \
  --cert /etc/xenolith/chain.pem --key /etc/xenolith/key.pem
```

**Windows PowerShell**

```powershell
.\xenolith.exe install --https memory.example --listen 192.0.2.10:8443 --cert C:\TLS\chain.pem --key C:\TLS\key.pem
```

Only the selected address serves HTTPS. The installer leaves DNS, certificate
issuance and firewall rules to you. Allow the port only from the networks
you intend to use. The local HTTP service stays on loopback.

- **Browser**. Open `https://memory.example:8443/ui/`. Run `xenolith pair`
  on the host, check the address it prints and enter the code on that page.
  A paired browser has full owner access.
- **App**. Use the command in **Settings → Connect an app**. Follow the
  steps below to grant only the permissions the app needs.

If the certificate or socket fails, local access stays available and the
installer reports the failure. Check the service log. Restart the service
after replacing the certificate. Run `xenolith install --no-https` on the
host to stop serving remote clients. To revoke remembered browsers,
use **Sign out all browsers** in Settings before disabling HTTPS.
Use [token revocation](access.md#tokens) to remove an app's grant.

## Pair an app

On a new computer, extract the archive for your OS. Run the included
`xenolith` executable directly (`./xenolith` on macOS and Linux,
`.\xenolith.exe` in PowerShell). Use a stable folder. Skip the local
installer when this computer should only connect to another server.

1. In an authenticated window on the server, open **Settings → Connect an app**.
2. Run `xenolith remote connect https://memory.example/mcp` on the new
   computer. You can also paste the HTTPS browser address ending in `/ui/`
   or use the server origin. Check the hostname before entering the code.
3. Choose **Read only** or **Read and save notes**. Both options cover the
   server's own memory. Use the manual workflow for a project or other space.
4. Paste the one-time app code at the prompt. Save the printed token ID for
   `xenolith token revoke <id>` on the server. The code expires in five
   minutes and the resulting grant lasts up to 30 days.
5. Set the app's MCP command to `xenolith remote serve` and its SessionStart
   command to `xenolith remote hook`. Use the full executable path. The
   command refuses to overwrite a profile. Use a dedicated
   `XENOLITH_CONFIG_DIR` for each app and set it in both commands.

## Manual setup and server configuration

Run Xenolith on a trusted machine. Give each client its own grant. The
client needs the `xenolith` executable and curl 7.84 or later. It needs no
local service or copy of the shared context.

For an existing reverse proxy or the 2.5.0 release, keep the service on loopback. In a dedicated HTTPS
virtual host with a certificate your clients trust, forward only the exact
MCP path. For example, inside an nginx TLS server block:

```nginx
location = /mcp {
    proxy_set_header Host $proxy_host;
    proxy_set_header Forwarded "";
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_pass http://127.0.0.1:47850/mcp;
}
location / { return 404; }
```

The proxy must replace client-supplied forwarding headers on every request. Keep Authorization and request
bodies out of logs. Set `publicUrl` to `https://memory.example` in the
server's config and restart it. Before issuing a token, check that
`curl -i -X POST https://memory.example/mcp` gets 401 and that
`/api`, `/ui` and `/status` get 404 from the proxy.

For a client that reads and sends notes to an existing project, run
`xenolith grant client:desk ctx:append:project:atlas` on the server.
Use `ctx:read:project:atlas` instead for a reader. Access to the server's
own memory needs an explicit scope such as `ctx:append:machine:local`.

**On the client**, pipe the token from a trusted source. For example, with
SSH access to the server, run the following in a shell:

```sh
ssh memory.example xenolith token create client:desk --days 30 |
  xenolith remote configure https://memory.example/mcp
xenolith remote hook
```

Save the token ID printed on stderr for revocation. The URL and token go
together in an owner-only `remote.json` in Xenolith's config directory.
Use a separate `XENOLITH_CONFIG_DIR` for each profile, set the same way
for configuration, the hook and the app. Any process running as you can
read the token. Keep it out of app settings, shell arguments and Git.

Replace the app's local Xenolith MCP entry with this stdio entry, using
the full executable path if needed:

```json
{ "command": "xenolith", "args": ["remote", "serve"] }
```

Use `xenolith remote hook` for SessionStart. The hook asks for preferences
in the first space the token can read. It sends no event or transcript.
The optional Stop reminder stays local. The installer still sets up local
connections, so check the commands after reinstalling.

Restart the app and call `context_start` to check the space. A failed
connection ends the remote server process. The hook returns a short
reminder instead. Neither reads a local wiki. To rotate, repeat the pipe,
restart the app and run `xenolith token revoke <old-id>` on the server.
To disconnect, revoke the token, remove the entries and delete the profile.
