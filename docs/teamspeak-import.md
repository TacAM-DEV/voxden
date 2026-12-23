# Move from TeamSpeak 3

VoxDen can take over a TeamSpeak 3 server: channels, groups, members, rights and bans.
Rights work the same way and keep their names, so nothing has to be converted.

The import reads a **copy of the server's database**: the file `ts3server.sqlitedb`, or a dump
if the server [uses MariaDB](#servers-with-mariadb). It never changes that file, needs no admin
login and no connection to the old server.

## Steps

1. **Copy the database.** Stop the TeamSpeak server, copy `ts3server.sqlitedb` from its
   folder (in the official container `/var/ts3server`) and start it again. A copy made
   while the server is running can be incomplete: the newest changes are in a second file,
   `ts3server.sqlitedb-wal`.

2. **Look at the report.** This changes nothing:

   ```
   voxden-server import-ts3 ts3server.sqlitedb
   ```

   It lists what is taken over, what is not, and which rights do nothing in VoxDen yet. If
   the file holds several servers, it lists them: choose one with `--server ID`.

   <img src="images/import-report.png" alt="The beginning of the report for a server with four channels, three server groups and four channel groups, with notes on a channel that keeps its password and on the query admin" width="600">

3. **Take it over.** Stop the VoxDen server, then:

   ```
   voxden-server import-ts3 ts3server.sqlitedb --apply
   ```

   This **replaces** the channels, groups, members and rights of the VoxDen server; bans
   are added. What was there before is saved next to it as `voxden-before-import-….db`.
   To go back, stop the server, delete `voxden.db`, `voxden.db-wal` and `voxden.db-shm`, and
   rename that file to `voxden.db`.

4. **Hand out the keys.** They are in `ts3-keys.txt` in the data folder, the first one is
   for yourself. Start VoxDen, connect and enter it under *Connection > Use a key*. Give
   everybody else their own key in private, then delete the file.

   <img src="images/usekey.png" alt="The window Use a key with a key entered" width="820">

### Icons of groups

They are not in the database, but in a folder of their own. Name it with `--icons FOLDER`:

- **From the server:** `files/virtualserver_1/internal/icons` in its folder (`1` is the server
  ID). Copy it along with the database.
- **From a TeamSpeak client**, if the server has lost them: every client keeps the icons it has
  seen, so everybody still sees them although the files are gone. The report names the groups
  without an icon and the folder to look in, on the computer of somebody who uses the server:
  `%APPDATA%\TS3Client\cache\…\icons`.

`--icons` can be given several times; if an icon is in two folders, the first one counts. GIF,
JPEG and BMP files become PNG files. Files over 8 KB or 64×64 pixels are left out.

### Servers with MariaDB

They have no `ts3server.sqlitedb`. Make a dump of the database instead; the TeamSpeak server
can keep running:

```
mariadb-dump --single-transaction --result-file=ts3.sql -u root -p teamspeak
```

`teamspeak` is the name of the database. If MariaDB runs in Docker:

```
docker exec CONTAINER sh -c 'mariadb-dump --single-transaction -u root -p"$MYSQL_ROOT_PASSWORD" teamspeak' > ts3.sql
```

(or `$MARIADB_ROOT_PASSWORD`, whichever the container was started with). Then use `ts3.sql`
in place of `ts3server.sqlitedb` in all steps. Dumps of `mysqldump` work the same way.

### Another data folder

If the server does not use the current folder for its data, name it first:
`voxden-server DATA_DIR import-ts3 ...`

### With Docker

In the folder of `docker-compose.yml`, with the copied file in the same place:

```
import="docker compose run --rm -v $PWD/ts3server.sqlitedb:/ts3.sqlitedb:ro voxden import-ts3 /ts3.sqlitedb"
$import                        # the report
docker compose stop
$import --apply
docker compose start
docker compose exec voxden cat /data/ts3-keys.txt
docker compose exec voxden rm /data/ts3-keys.txt      # when everybody has their key
```

For the icons, add `-v $PWD/icons:/icons:ro` before `voxden` and `--icons /icons` at the end.

If it cannot read the file: `chmod 644 ts3server.sqlitedb`, and delete the copy afterwards.

## Why everybody needs a key

VoxDen knows people by their own key pair, not by their TeamSpeak identity. A nickname or
a TeamSpeak ID proves nothing, as anybody could claim to be the admin. So each person with
a group or rights of their own gets a key. It works once and gives its user the old groups
and rights. People without any need none: they are guests as before.

Somebody lost the key? `voxden-server member-key NAME` prints a new one, as long as the
old one has not been used.

## What is taken over

| TeamSpeak 3 | VoxDen |
| --- | --- |
| Channel tree with order, names, topics, descriptions | Same |
| BBCode in descriptions | Same, with pictures from the web, see [descriptions](client.md#descriptions-of-channels); not files of the TeamSpeak server |
| User limit and needed talk power of a channel | Same |
| Server groups and channel groups with their members | Same |
| Rights of groups, channels, users and users in a channel, with skip, negate and grant | Same |
| Default groups and the first channel | Same |
| Bans by IP address | Same |
| Channel passwords | The old password still opens the channel, until an admin sets a new one. If the file holds no readable password, the channel stays closed until then |
| Server password | Set it in `voxden-server.toml` |
| Bans by identity | Cannot be checked in VoxDen. These people get no key |
| Bans by name or address pattern | No |
| User limit including the channels inside | No |
| Hiding who is in a channel (subscribe power) | No, everybody sees it |
| Rights for text messages and pokes | Same, they work at once |
| Rights for profile pictures, connection details and IP addresses | Same, they work at once |
| Icons of groups | Same, with [`--icons`](#icons-of-groups); the icons TeamSpeak has built in show pictures of VoxDen |
| Files, offline messages, complaints | No |
| Picture of the server (host banner) | No, but the report tells its address: save it and add it with *Server > Server picture…* |
| Profile pictures (avatars) | No, everybody sets theirs again |

Rights for things that VoxDen does not have are stored all the same. They start to work
when VoxDen gets the feature.

One thing is adjusted: on a TeamSpeak server the query admin stands above all groups, and
groups made that way often ask for more power than any group has. VoxDen has no query
admin, so the group with the most power takes that place and can manage everything.

## Privacy

The database holds IP addresses and password hashes of everybody who was ever on the
server. Do not share the copy, and delete it after the import.

To check the old channel passwords, `voxden.db` keeps what TeamSpeak 3 kept of them: a hash
that is much quicker to guess than VoxDen's own, and the key pair of the old virtual server,
which TeamSpeak 3 uses to salt it. Set new channel passwords when you can, and keep
`voxden.db` as private as the TeamSpeak 3 database.

---

VoxDen is an independent project. It is not affiliated with or endorsed by TeamSpeak
Systems GmbH; TeamSpeak is their trademark.
