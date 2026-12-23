**A picture for your server** at the top right, as in TeamSpeak 3, with a page that opens on a click if you like. Admins choose it with *Server > Server picture…*. Your server keeps it itself, so no web address learns who is there. [More](https://github.com/TacAM-DEV/voxden/blob/main/docs/client.md#the-picture-of-the-server)

**Move from TeamSpeak 3 with MariaDB too.** `voxden-server import-ts3` now also reads a dump of the database, so servers without a `ts3server.sqlitedb` can move. The old server keeps running while you make it. [Step by step](https://github.com/TacAM-DEV/voxden/blob/main/docs/teamspeak-import.md#servers-with-mariadb)

**Group icons that your TeamSpeak server has lost** can come from the cache of a TeamSpeak client, where they often still are. The import tells which groups lack an icon and which folder to look in, and it now takes GIF, JPEG and BMP icons as well.

**Channel names look right.** Names with lines, stars and brackets, such as `╠●Talk` or `《★》`, showed empty boxes. Long names end with "…", and the icons of somebody with many groups no longer cover the name.

**Delete sound packs** you do not need any more with ✖ in *Settings > Sounds*.

**Works with servers and clients of 0.2 to 0.12.** The picture of the server needs server and client of 0.13, the import only the new server. Clients of 0.2 to 0.12 offer this update by themselves.

All changes are in the [changelog](https://github.com/TacAM-DEV/voxden/blob/main/CHANGELOG.md).
