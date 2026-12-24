#!/sys/apps/basic
' Gives the files of a folder one name with numbers: photo-001.png, photo-002.png, ...
'   number.bas FOLDER ENDING NAME [yes]
' Without yes it only shows what it would do.
IF ARGC < 3 THEN
    PRINT "usage: number.bas FOLDER ENDING NAME [yes]"
    END 2
END IF
folder$ = ARG$(1)
ending$ = "." & ARG$(2)
sure = (ARG$(4) = "yes")

' All names first: the folder changes while files are renamed.
DIM names$(1 TO 10000)
count = 0
one$ = DIR$(folder$ & "/*" & ending$)
WHILE one$ <> "" AND count < 10000
    count += 1
    names$(count) = one$
    one$ = DIR$
WEND

done = 0
FOR i = 1 TO count
    new$ = ARG$(3) & "-" & FORMAT$(i, "000") & ending$
    IF names$(i) = new$ THEN CONTINUE FOR
    IF EXISTS(folder$ & "/" & new$) THEN
        PRINT names$(i); ": there is a "; new$; " already"
        CONTINUE FOR
    END IF
    PRINT names$(i); " -> "; new$
    IF sure THEN MOVE folder$ & "/" & names$(i), folder$ & "/" & new$
    done += 1
NEXT
PRINT done; " of "; count; " files"
IF NOT sure AND done > 0 THEN PRINT "Nothing is renamed yet: add yes at the end."
