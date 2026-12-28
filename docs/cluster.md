# Several servers behind one address

`flakyfy cluster` stands in front of several Flakyfy or Navidrome servers. Your apps sign in to its
address and see one library:

- **One library.** Albums, songs, artists, playlists, genres and searches of every server, in one
  list. A song or album that several servers have is listed once.
- **Playback goes on.** Each song streams from the server that has it. When that server is down and
  another has the same song, it comes from there, under the same id, so saved queues and downloads in
  the app stay right.
- **A server that is down only takes its own music with it.** Whatever only it has is missing until
  it is back. It is noticed at the next request, or within about 10 seconds.

Your servers are not changed, and apps can still use each one directly.

## Set it up

1. Give everyone **the same username and password on every server** they should use. Someone with an
   account on one server only sees that server's music.
2. Copy [`deploy/cluster/docker-compose.yml`](../deploy/cluster/docker-compose.yml) to a folder of its
   own, with a `.env` beside it:

   ```ini
   FLAKYFY_CLUSTER_SERVERS=home=http://192.168.1.10:5274,attic=http://192.168.1.11:5274
   FLAKYFY_CLUSTER_USER=admin
   FLAKYFY_CLUSTER_PASSWORD=...
   ```

3. `docker compose up -d`, then point your apps at `http://<this machine>:5280`.
4. Open `http://<this machine>:5280/cluster` and sign in with the same account: it shows each
   server, whether it is up, and how many songs are on more than one.

| Setting | What it is |
| --- | --- |
| `FLAKYFY_CLUSTER_SERVERS` | `name=address`, separated by commas. Names are letters and digits. **The first is the main server.** |
| `FLAKYFY_CLUSTER_USER`, `FLAKYFY_CLUSTER_PASSWORD` | An account every server knows and that sees all the music. It reads the libraries at the start and every 15 minutes, to find what several servers have. Without it nothing is matched: songs are listed twice, and do not go on from another server. |
| `FLAKYFY_CLUSTER_PORT` | The port it listens on (8080). |
| `FLAKYFY_CLUSTER_DATA` | Where it keeps what it read (`/app/config`). |

Names are part of the ids apps save. **Do not rename a server or change which one is first** later:
apps would have to sync again. Adding one at the end is fine.

On each Flakyfy, list the cluster's address under **Music server**, **Reverse proxy**, **Trusted
proxies**. Otherwise its sign-in limit counts everyone as one person.

If you use HTTPS from outside, put your reverse proxy in front of the cluster as you would in front of
Flakyfy.

## When a machine fails

For music that keeps playing when a server fails, that music has to be on two of them. The cluster
does not copy files: use Syncthing, `rsync` or your NAS for that, and give each server a Navidrome of
its own.

The cluster itself is one more thing that can fail. Run it on two machines with the same values:
both give the same ids, so an app does not notice which one answers. Then let one address lead to
whichever is there:

- **Keepalived** moves one IP address between the two machines. Check
  `http://127.0.0.1:5280/cluster/health`: it answers 200 while at least one server is up, else 503.

  ```conf
  vrrp_script flakyfy {
      script "/usr/bin/curl -fsS -m 3 http://127.0.0.1:5280/cluster/health"
      interval 5
      fall 2
  }
  vrrp_instance music {
      state BACKUP
      interface eth0
      virtual_router_id 51
      priority 100            # 90 on the other machine
      virtual_ipaddress { 192.168.1.50/24 }
      track_script { flakyfy }
  }
  ```

- Or a load balancer you already have, with the same health address.

A song that is playing when its server fails usually plays on from what the app has loaded; the app
asks again for the rest.

## What to know

- **Hearts and ratings** go to every server that has the song and is up. One that is down does not
  get them later.
- **Plays** count once, on the server the song came from.
- **Playlists** stay on the server they were made on and hold that server's songs. Adding a song only
  another server has is refused. A new playlist goes to the first server that has all its songs.
- **The saved play queue** is kept on the first server that is up; songs that server lacks are left out.
- **Finding music online** (search, radio, downloads) is done by the first Flakyfy that is up.
- **The dashboard, the Family page and Navidrome's pages** at this address are the main server's. The
  others' are at their own addresses. While the main server is down those pages are too.
- Settings and passwords are not copied between servers.
- Two songs are the same when title, artist and album match and their lengths are within two
  seconds. The sound may still differ: one can be FLAC and the other MP3.
- Apps should use the cluster's address **or** a server's own, not both as the same account in one
  app: the ids of the second and later servers differ.
