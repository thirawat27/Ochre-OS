' Packs a folder into a file with today's date in its name, and keeps the last few of them.
'   backup.bas FOLDER [TARGET FOLDER]
'$IMPORT:'collections'
'$IMPORT:'path'
'$IMPORT:'ochre.system'
CONST KEEP = 5

IF _COMMANDCOUNT = 0 THEN
    PRINT "usage: backup.bas FOLDER [TARGET FOLDER]"
    SYSTEM 2
END IF
folder$ = COMMAND$(1)
target$ = COMMAND$(2)
IF target$ = "" THEN target$ = "/home/Backups"
IF _DIREXISTS(folder$) = 0 THEN
    PRINT folder$; " is not a folder"
    SYSTEM 1
END IF
IF _DIREXISTS(target$) = 0 THEN MKDIR target$

' DATE$ is month-day-year; the other way round, the names are in order.
stem$ = Path_Base$(folder$) + "-"
day$ = MID$(DATE$, 7) + "-" + LEFT$(DATE$, 5)
file$ = target$ + "/" + stem$ + day$ + ".tar.gz"
lf$ = CHR$(10)
status = System_Run&("tar", "-czf" + lf$ + file$ + lf$ + folder$)
IF status <> 0 THEN
    PRINT "The backup failed."
    SYSTEM status
END IF
OPEN file$ FOR BINARY AS #1
PRINT USING "Made & (#,###,###.# KB)"; file$; LOF(1) / 1024
CLOSE #1

' The oldest one is the first.
DIM names AS List, old AS List
names.Split System_List$(target$, "tar.gz"), lf$
FOR i = 0 TO names.Count - 1
    IF LEFT$(names.Get(i), LEN(stem$)) = stem$ THEN old.Add names.Get(i)
NEXT
FOR i = 0 TO old.Count - KEEP - 1
    KILL target$ + "/" + old.Get(i)
    PRINT "Removed "; old.Get(i)
NEXT
