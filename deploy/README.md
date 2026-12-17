# AI Portal: deploy in a closed network

Files here:

| File | What it is |
|---|---|
| `ai-portal-0.1.1-images.tar` | Docker images: `ai-portal:0.1.1` and `postgres:16` |
| `ai-portal-0.1.1-images.tar.sha256` | Checksum, to verify the copy |
| `docker-compose.yml` | The Portainer stack (Traefik labels, internal network) |
| `stack.env.example` | Stack variables: copy to `stack.env`, fill in the two secrets |

## 1. Carry the images in and push them to the registry

On the Docker host inside the network:

```sh
sha256sum -c ai-portal-0.1.1-images.tar.sha256
docker load -i ai-portal-0.1.1-images.tar
docker tag ai-portal:0.1.1 registry.example.local:5000/ai-portal:0.1.1
docker tag postgres:16     registry.example.local:5000/postgres:16
docker push registry.example.local:5000/ai-portal:0.1.1
docker push registry.example.local:5000/postgres:16
```



## 2. Create the stack in Portainer

1. Stacks > Add stack > name `ai-portal` > Web editor: paste `docker-compose.yml`.
2. Environment variables > Load variables from .env file: `stack.env`.
   Check `AIP_HOSTNAME`, `AI_BASE_URL` and the network ranges. Keep `AIP_SECRET_KEY` in the password safe.
3. Deploy. Check: `curl http://127.0.0.1:8091/healthz` on the host prints `ok`.
4. Add a DNS record for `AIP_HOSTNAME` pointing at Traefik.

## 3. First sign-in

1. Open `https://ai.example.local`, sign in as `admin` / `admin`, and choose a new password.
2. Settings > General: check the portal address.
3. Settings > LDAP: type the bind password of the service account, Test connection, Save.
   Optional: Admin group (CN) makes members of that AD group portal admins.
4. Settings > SSO (Keycloak): create a confidential client `ai-portal` in the realm with the
   redirect URI shown on the page, paste the client secret, Test, enable, Save.
   For admin rights from Keycloak, put a realm role or group name in "Admin role or group",
   and add a "groups" mapper to the client if you want group sync.
5. Connections: the OLLA connection from `AI_BASE_URL` is there. Test, then Import from server
   and publish the models. Add `fast` and `deep` as public names (Models > Add model),
   set a concurrency limit on `deep`, and restrict models to groups where needed.
6. Settings > Default quota, and Groups > Group quota, for token limits.

## 4. Point the clients at the gateway

* **Open WebUI**: API keys > Create service key (owner: admin, kind: service). In Open WebUI,
  Admin > Settings > Connections > OpenAI API: URL `https://ai.example.local/v1`, key = the service key.
  Set `ENABLE_FORWARD_USER_INFO_HEADERS=true` on Open WebUI so the portal counts usage per user.
  (Or the Ollama API connection: `https://ai.example.local/ollama` with the same key.)
* **OpenCode**: each user creates a key under My keys; "How to connect" shows a ready `opencode.json`.
* Keep OLLA reachable only from the portal (firewall rule for the `AIP_SUBNET_UPSTREAM` range), so all
  traffic goes through the per-user keys, quotas and the request log.

## Notes

* Prompts and answers are never stored; only metadata and token counts (request log, kept 365 days by default).
* Upgrade: push the new image, change `AIP_VERSION`, Update the stack. Database migrations run at start.
* Backup: `docker exec ai-portal-db pg_dump -U aiportal aiportal > ai-portal-$(date +%F).sql`
