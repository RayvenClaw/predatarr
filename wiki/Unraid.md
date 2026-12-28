predatarr has a template in Unraid's Community Apps.

## Install it

1. In the Unraid terminal, make the key that encrypts what predatarr stores, and keep a copy somewhere else:

   ```sh
   openssl rand -hex 32
   ```

2. Open **Apps**, search for *predatarr* and install it. Fill in:

   | Field | What goes in |
   |---|---|
   | Secret Key | The 64 characters from step 1 |
   | Admin Password | 12 to 256 characters, for the first user, `admin` |
   | Server Address | The address of your server, such as `192.168.1.20` |

3. Open the **WebUI** from the container's menu, accept the certificate once and sign in as `admin`.

Then follow [First steps](https://github.com/RayvenClaw/predatarr/wiki/First-steps).

## Good to know

- **Connecting Radarr and Sonarr.** Use the server's address and their port, not `localhost`.
- **`/data` cannot be written.** The container runs as `99:100`. Run `chown -R 99:100 /mnt/user/appdata/predatarr`.
- **Console does not work**, because the image has no shell. Use the Unraid terminal: `docker exec predatarr /predatarr user list`.
- **Videos on a share.** Set **Offline Videos** (advanced view) to a folder that `99:100` can write to.
- **Other settings.** Add any [variable](https://github.com/RayvenClaw/predatarr/wiki/Configuration) with **Add another Path, Port, Variable, Label or Device**.
- **Upgrades.** The template follows `:latest`. Put a tag such as `:v6.5.0` into **Repository** to decide yourself.
