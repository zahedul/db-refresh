# Decant - User Guide

Decant keeps a PostgreSQL database up to date with your backups. It finds database dumps in an S3 bucket, downloads them to your Mac, and restores them into the database you choose - for any project, as often as you like.

**Typical day:** open the app, pick your database, click **Refresh from newest**, confirm. That's it.

---

## 1. Before you start

You need:

- **A Mac with Apple Silicon** (M1 or newer) running **macOS 13** or later.
- **AWS access to the bucket** with your dumps, set up on your Mac in `~/.aws`:
  - with access keys: run `aws configure` in Terminal, or
  - with SSO: run `aws configure sso`, then `aws sso login --profile <name>` when your login expires.
- **PostgreSQL client tools** (`pg_restore`, `psql`). Install them with Homebrew: `brew install libpq`. **Settings** shows whether Decant found them.
- **A PostgreSQL server** with the database you want to refresh, and a user that can create and drop tables in it.

## 2. Install

1. Open the `.dmg` file and drag **Decant** into **Applications**.
2. Open Decant from Applications. The first time, macOS blocks it because it isn't from the App Store.
3. Open **System Settings → Privacy & Security**, scroll down, and click **Open Anyway**. You only do this once.

Prefer Terminal? Instead of steps 2 and 3, run once:
`xattr -dr com.apple.quarantine "/Applications/Decant.app"`

**Coming from DB Refresh?** Decant is its new name. Your databases, settings and saved passwords are picked up the first time you open Decant. The old settings folder is left as it was, so you can remove the old app when you're ready.

---

## 3. Add your database

1. Click **Add database**.
2. Fill in the form:
   - **Paste a connection URL to fill this in** - for example `postgres://app_user:password@localhost:5432/app_db`. The box empties itself once it is read, because the URL can contain your password.
   - **Connection** - host, port, database and user.
   - **Backup source** - the AWS profile, bucket and folder where this database's dumps are. **Name contains** is optional and narrows the list, for example `prod_`.
3. Open the other sections if you need them. Each shows its current value:
   - **Password** - turn on **Remember it in Keychain** so you never type it again. **Ask for Touch ID before using it** asks for your fingerprint, or your Mac password if Touch ID isn't available. Leave the password empty if it's in your `~/.pgpass` file.
   - **Before restoring** - what happens to the data that is already there. See the table below.
   - **Name** - what the sidebar shows, and the **Dump prefix**.
4. Click **Test connection**, then **Save**.

| Before restoring | What it does |
|---|---|
| **Drop the dump's schemas** (default) | Drops every schema listed in the dump, such as `auth` or `billing`, then restores. Other schemas are kept. Your user must own those schemas. If one can't be dropped, nothing is changed. |
| **Recreate the database** | Drops the whole database and creates it again. Your user must own it and be allowed to create databases. |
| **Replace objects** | Replaces only what is in the dump. Can leave a mix of old and new data, so use it only if the other two aren't possible. |

**About the public schema:** dumps usually don't list PostgreSQL's built-in `public` schema. With **Drop the dump's schemas**, the tables in the dump are replaced there, but tables that exist only in your database stay. Choose **Recreate the database** for an exact copy.

### Local and remote databases

A database is **Local** when its host is this Mac: `localhost`, `127.0.0.1`, `::1` or a socket path. Everything else is **Remote**. Remote databases are always orange, and Decant asks you to type the database's name before each restore.

### What is a dump prefix?

If your dumps are named like `prod_2026-11-20.dump` and `stg_2026-11-20.dump`, the part before the `_` tells which database they belong to. Give each database its prefix (`prod`, `stg`), and **Browse S3** suggests the right database for each dump.

---

## 4. Refresh a database in one click

1. Pick the database in the sidebar.
2. Click **Refresh from newest**. Decant searches S3 again, so you always get the newest dump.
3. Check what will happen: the dump, its size, whether it is downloaded first, where it goes and what will be lost.
4. For a remote database, type its name. If no password is saved, type it, or leave it empty to use `~/.pgpass`.
5. Click **Replace data**.

> **Important:** restoring **replaces** data and can't be undone.

The bar at the bottom shows each step, and you can use the rest of the app while it runs. Only one restore runs at a time.

### Reading the result

| Message | What it means |
|---|---|
| *app_db is up to date with the backup* | Everything was restored. |
| *app_db was restored, but 3 items were skipped* | The data is in, but some items failed. This is often harmless, for example an extension that isn't installed. The log opens to show them. |
| *Restore into app_db failed while …* | The restore stopped at that step. The log opens to show why. |
| *Restore into app_db was cancelled* | You clicked **Cancel**. The message says whether data may be missing. If so, restore again. |

In the log, **Problems** shows only errors and warnings, and **Copy log** copies all of it.

---

## 5. Restore an older dump

The **Backups** list on a database's page has two places:

- **S3** - the dumps in this database's backup source, newest first. **Download** saves one to your Mac. **Restore…** restores it, and downloads it first if needed. **On this Mac** means it is already downloaded; click it to show the file in Finder.
- **On this Mac** - the dumps of this database in your download folder. **Choose another file…** restores a dump from anywhere else on your Mac.

Times are when the backup was made, in UTC.

If the database has no backup source yet, click **Use s3://…** to take the place you last searched in **Browse S3**, or **Choose a source…** to fill it in.

---

## 6. Browse S3

Use **Browse S3** to look through any bucket, or to restore a dump into another database.

1. Choose the **AWS profile** and type the **Bucket**.
2. Click **Folder** to look through the bucket's folders. Click one to go inside, then **Use …** to select it.
3. Optionally type **Name contains**, then click **Search**.

The buttons above the list show only the dumps with one prefix. The coloured edge of a row is the colour of the database with that prefix.

- **Download** asks for a file name first. You can add a database's prefix with one click. If you leave out `.dump`, it is added.
- **Restore into…** suggests the database with the matching prefix. You can choose another one.

---

## 7. Settings and your data

- **Download folder** - where dumps are saved, and how much space they use. **Change…** picks another folder, and **Use ~/Downloads** goes back.
- **PostgreSQL tools** - whether `pg_restore` and `psql` were found, and where.
- **AWS profiles** - how each profile signs in, and whether it is ready. For an expired SSO login, **Copy sign-in command** gives you the command to run in Terminal. Decant never signs in for you.

| What | Where |
|---|---|
| Bucket, folder, databases (no passwords) | `~/Library/Application Support/decant/settings.json` |
| Database passwords | macOS **Keychain** (encrypted), under `dev.dbrefresh.app` |
| Downloaded dumps | `~/Downloads`, or the folder you chose |
| AWS keys | Only in your own `~/.aws` files. Decant never stores them. |

Nothing is sent anywhere except to your S3 bucket (to list and download) and your database (to restore). Passwords are only given to the PostgreSQL tools while they run.

---

## 8. Troubleshooting

**"The AWS login for … has expired"**
Click **Copy sign-in command**, run it in Terminal, then click **Try again**. Dumps under **On this Mac** still work in the meantime.

**"Access denied" / "Bucket … does not exist" / "different region"**
Check the bucket name, and that your profile has access to it. For region errors, set the right `region` for that profile in `~/.aws/config`.

**"… was replaced in S3 while downloading"**
A new backup was uploaded under the same name during your download, so Decant stopped rather than mix two versions. Download it again.

**"… holds too many files to be sure which dump is the newest"**
**Refresh from newest** looks through at most 50,000 files, and S3 doesn't list them by date. Click **Edit** and choose a narrower **Folder**. **Name contains** doesn't help here.

**"Your saved settings could not be read"**
The settings file was damaged, so the app started with defaults. The message says where the old file was kept. Add your databases again, or quit the app, repair that file and rename it back to `settings.json`. If the message says the file could not be set aside, changes are not saved until you fix or move it and reopen the app.

**Downloads are slow**
Decant fetches 8 parts of a dump at once. If it's still slow, the limit is usually your network or VPN - try without the VPN if your setup allows it.

**"Install the PostgreSQL tools to restore backups"**
Run `brew install libpq` in Terminal, then click **Check again**.

**"Could not connect: … password authentication failed"**
Click **Edit**, open **Password**, type it again, keep **Remember it in Keychain** on, and click **Save**.

**macOS asks for your Mac password to allow Keychain access**
Click **Always Allow**. Builds signed with the app's signing certificate keep that permission across updates, so this should be a one-time question. (The Touch ID prompt is different: it appears on purpose when **Ask for Touch ID before using it** is on.)

**"Touch ID was cancelled, so the saved password was not used"**
You dismissed the fingerprint prompt. Restore again and confirm with Touch ID, or type the password in the dialog instead.

**"Decant can't be opened" / "is damaged"**
See *Install* above: **Open Anyway** in Privacy & Security, or the `xattr` command.

**"cannot drop schema … because other objects depend on it" and "schema … already exists"**
Your local database contains objects that are not in the dump (for example tables from local work), and the database is set to **Replace objects**. Leftovers can block the restore and leave old and new rows mixed. Edit the database, choose **Drop the dump's schemas** under **Before restoring**, and restore again.

**"Could not drop the schemas, so nothing was changed"**
**Drop the dump's schemas** needs your database user to own those schemas. Ask your database admin to run `ALTER SCHEMA <name> OWNER TO <your user>;` for each, or choose another mode. Nothing was dropped.

**"… may not create databases, so … was left untouched"**
**Recreate the database** needs permission to create databases. Ask your database admin to run `ALTER ROLE <your user> CREATEDB;` - or choose **Drop the dump's schemas**. Nothing was deleted.

**Some items were skipped**
Click **Problems** in the log. Messages about extensions, owners or roles are usually safe to ignore. If tables you need are missing, share the copied log with your team.

---

## 9. Questions

**Can I use it for several projects?**
Yes. Add one database per project, each with its own backup source (bucket and folder).

**How do I free up disk space?**
Delete old `.dump` files from your download folder. **Settings** shows how much space they use.

**Does deleting a database in Decant delete the real one?**
No. **Edit → Delete** only removes it from Decant, together with its saved password.

**How do I uninstall?**
Drag **Decant** from Applications to the Trash. To remove its data too, delete `~/Library/Application Support/decant/`, the downloaded `.dump` files, and the `dev.dbrefresh.app` items in Keychain Access.
