# Unraid

predatarr has a template for Unraid's Community Apps. It lives with the templates of RayvenClaw's other apps in
[RayvenClaw/unraid-ca](https://github.com/RayvenClaw/unraid-ca/blob/main/templates/predatarr.xml).

## Install it

1. In the Unraid terminal, make the key that encrypts what predatarr stores, and keep a copy somewhere else:

   ```sh
   openssl rand -hex 32
   ```

2. Open **Apps**, search for *predatarr* and install it. Fill in:

   | Field | What goes in |
   |---|---|
   | Secret Key | The 64 characters from step 1. If they are lost, every stored key and password has to be entered again. |
   | Admin Password | 12 to 256 characters, for the first user, `admin`. It is read only while no user exists. |
   | Server Address | The address of your server, such as `192.168.1.20`. The generated certificate is made valid for it. |

3. Open the **WebUI** from the container's menu. The browser warns once about the certificate predatarr made
   ([how to end that](https.md)). Sign in as `admin` and follow the *Get started* card on the Dashboard.

If Radarr and Sonarr run on the same server, connect them by the server's address and their port, not by
`localhost`: inside the container that is predatarr itself.

## Good to know

- The container runs as `99:100` (`nobody:users`), the owner of Unraid's appdata folders. If the log says that `/data`
  cannot be written, run `chown -R 99:100 /mnt/user/appdata/predatarr`.
- **Console** in the container's menu does not work, because the image has no shell. Run the
  [commands](configuration.md#commands) in the Unraid terminal, for example `docker exec predatarr /predatarr user list`.
- Videos you keep on the server go into the appdata folder. To put them on a share, set **Offline Videos** (advanced
  view) to a folder that `99:100` can write to.
- For any other [setting](configuration.md#environment-variables), add a variable to the container with
  **Add another Path, Port, Variable, Label or Device**.
- The template follows `:latest`. To decide yourself when to upgrade, put a version tag such as `:v6.0.0` into
  **Repository**. Read [Upgrading](upgrading.md) before you go back to an older one.
