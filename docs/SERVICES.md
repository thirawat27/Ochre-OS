# Services

A service is a program that runs without anybody at the screen, such as a web server. The
manager `services` (`userland/system/services`) starts services when the computer starts, with the
desktop and in text mode, writes down what they say, and starts one again that crashed.

```sh
service list                  # all services and what they do now
service status httpd
admin service log httpd        # the last 32 KiB that it wrote
admin service start httpd      # until the computer starts again
admin service stop httpd
admin service restart httpd
admin service enable httpd     # now, and whenever the computer starts
admin service disable httpd    # stops it, and it stays off
```

Everybody may use `list` and `status`. `log` is for root and the user that the service runs as,
the rest for root and the account that the service file names with `control`.

## Service files

A service is a file `NAME.service`. The name has small letters, digits and `-`, 32 at most. The
files of the system are in `/sys/services`; root's own go to `/home/.ochre/services`, and one with
the same name counts instead of the system's.

```ini
# Lines that begin like this are comments.
about = Web server for /home/www
program = /sys/apps/httpd
arguments = -p 80 "/home/my pages"
user = 990
boot = yes
restart = on-failure
```

| Key | |
|---|---|
| `program` | the whole path (required) |
| `user` | the name of an account or a number (required). A number needs no account, and owns nothing: right for most services |
| `arguments` | separated by spaces; double quotes keep words together |
| `boot` | `yes` or `no` (`no`): whether it starts with the computer, unless `enable` or `disable` said otherwise |
| `restart` | `on-failure` (as it is without this line): after a crash or an exit code other than 0. `always`, `never` |
| `control` | an account besides root that may start, stop, enable and disable the service |
| `about` | a few words for `service status` |

An unknown key or value is an error that `service status` shows; the service does not run then.
The files are read again at every `service` command. What runs already goes on as it is until
`restart`.

A file counts only if nobody but root can change it: it and the folders above it must belong to
root, be no links, and not be writable by others. The same goes for the program of a service with
`user = root`. To make one:

```sh
admin cp my.service /home/.ochre/services/my.service
admin service enable my
```

## What happens to a service

- It starts in `/`, with `USER` and `HOME`, an empty input, and its output going to the log.
- After a crash it waits 1 second, then 2, 4 and 8. At the fifth end in a row that came within 10
  seconds of its start it is given up, with a line in the system's log, until `service start`.
- `stop` sends `SIGTERM`, and kills it after 5 seconds. Programs that it started end with it.
- Before the computer goes off or starts again, all services are ended in that way.
- If the manager itself crashes, the kernel starts it again (`kernel/src/services.rs`). The new one
  ends the services that were left and starts those that start with the computer.
- In the recovery and install modes no services run.

`service` talks to the manager through the local socket `ochre.services`. The kernel lets only root
listen on names that begin with `ochre.`, and tells the manager which process asks; the manager
looks up its user for each request. A request is a command and the name of a service, so there is
no way to make it run anything else.

## The web server

`httpd` gives the files of a folder to web browsers. It is there as a service that is off:

```sh
admin mkdir /home/www
admin service enable httpd
```

`httpd [-p PORT] [-l] [-c MOST] FOLDER`: `-l` lists folders without an `index.html` (otherwise 403),
`-c` is how many connections it keeps at once (200 at most).

- `GET` and `HEAD`, `If-Modified-Since`, one byte range, several requests on one connection. No
  uploads, programs or encryption.
- Never given: hidden files (`.name`), links, anything outside the folder. A sandbox holds the
  program to reading this folder even if its own checks were wrong.
- Limits: 8 KiB and 64 lines for the head of a request, 10 seconds for it to arrive, 15 seconds
  between two requests, 4 KiB in 30 seconds for a client that reads. When all places are taken, a
  new client gets the place of the one that has done nothing for longest.
