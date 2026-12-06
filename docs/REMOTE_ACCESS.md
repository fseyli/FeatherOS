# Using Feather away from home

The Android and Windows apps connect in this order:

1. **Home network**: found automatically on your Wi-Fi, and remembered.
2. **Remote address**: an **HTTPS** address that reaches your server from
   anywhere, used automatically when you're away.

Because the remote address is plain HTTPS, your phone doesn't need a VPN app
(an ad blocker that uses Android's VPN slot, like AdGuard, keeps working).

Give the apps the remote address in:
- **Android**: Sign in → *Connect from anywhere*, or later in **Settings → Connection**.
- **Windows**: Sign in → *Away from home? Add a remote address*, or later in **Settings → Connection**.

## Before you open your server to the internet

The remote address puts your sign-in page on the internet. First:

- **Turn on two-step sign-in**: Settings → Account & 2FA. Either an
  authenticator app, or **Approve on your phone** (sign-ins wait for a tap on
  your phone, choosing the number shown on the screen).
- Each phone and PC has its own key you can revoke (Settings → Account & 2FA →
  Paired devices). A lost phone can be marked **lost**: it's locked out at once
  and wipes Feather's data from itself the next time it connects.
- Repeated wrong passwords are locked out automatically.

## Option A: Tailscale Funnel

Feather OS installs Tailscale. Sign the server in to your tailnet once, then
publish Feather on port 8443:

```bash
sudo tailscale up
sudo tailscale funnel --bg --https=8443 http://127.0.0.1:8080
sudo tailscale funnel status
```

Your remote address is then `https://<server-name>.<your-tailnet>.ts.net:8443`.
Turn it off with `sudo tailscale funnel --https=8443 off`. Funnel allows only
ports 443, 8443 and 10000. Feather restarts cleanly with Funnel on 8443: it
pauses the Funnel while it starts, then turns it back on.

If Tailscale runs in a container instead, prefix the commands with
`docker exec tailscale`.

## Option B: Cloudflare Tunnel (your own domain)

Create a tunnel in the Cloudflare dashboard, install `cloudflared` on the
server, and add a public hostname such as `feather.example.com` pointing to
`http://localhost:8080`. Use `https://feather.example.com` as the remote
address. Cloudflare Access can add an extra sign-in in front.

## Option C: your own reverse proxy

Feather leaves ports 80 and 443 free, so Caddy, Nginx Proxy Manager or Traefik
can run as apps and forward a domain to `http://127.0.0.1:8080`. Make sure the
proxy passes WebSocket upgrades (needed for live stats, the terminal and watch
together) and `X-Forwarded-For`.

## Option D: a VPN

Already use WireGuard or Tailscale on your devices? Add the server's VPN
address (for example `http://100.x.y.z:8080`) as the remote address; nothing is
exposed to the internet.
