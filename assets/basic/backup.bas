#!/sys/apps/basic
' Packs a folder into a file with today's date in its name, and keeps the last few of them.
'   backup.bas FOLDER [TARGET FOLDER]
CONST KEEP = 5

IF ARGC = 0 THEN
    PRINT "usage: backup.bas FOLDER [TARGET FOLDER]"
    END 2
END IF
folder$ = ARG$(1)
target$ = ARG$(2)
IF target$ = "" THEN target$ = "/home/Backups"
IF NOT ISDIR(folder$) THEN
    PRINT folder$; " is not a folder"
    END 1
END IF
IF NOT EXISTS(target$) THEN MKDIR target$

name$ = MID$(folder$, INSTRREV(folder$, "/") + 1)
file$ = target$ & "/" & name$ & "-" & DATE$ & ".tar.gz"
RUN "tar", "-czf", file$, folder$
IF STATUS <> 0 THEN
    PRINT "The backup failed."
    END STATUS
END IF
PRINT "Made "; file$; " ("; FORMAT$(FILELEN(file$) / 1024, "#,##0.0"); " KB)"

' The names have the date in them, so the oldest one is the first.
count = 0
old$ = DIR$(target$ & "/" & name$ & "-*.tar.gz")
WHILE old$ <> ""
    count += 1
    old$ = DIR$
WEND
old$ = DIR$(target$ & "/" & name$ & "-*.tar.gz")
WHILE count > KEEP
    DELETE target$ & "/" & old$
    PRINT "Removed "; old$
    old$ = DIR$
    count -= 1
WEND
