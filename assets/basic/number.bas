' Gives the files of a folder one name with numbers: photo-001.png, photo-002.png, ...
'   number.bas FOLDER ENDING NAME [yes]
' Without yes it only shows what it would do.
'$IMPORT:'collections'
'$IMPORT:'strings'
'$IMPORT:'ochre.system'
IF _COMMANDCOUNT < 3 THEN
    PRINT "usage: number.bas FOLDER ENDING NAME [yes]"
    SYSTEM 2
END IF
folder$ = COMMAND$(1) + "/"
ending$ = "." + COMMAND$(2)
sure = (COMMAND$(4) = "yes")

DIM names AS List
all$ = System_List$(folder$, COMMAND$(2))
IF LEN(all$) THEN names.Split all$, CHR$(10)

FOR i = 0 TO names.Count - 1
    old$ = names.Get(i)
    new$ = COMMAND$(3) + "-" + Str_PadLeft$(_TOSTR$(i + 1), 3, "0") + ending$
    IF old$ = new$ THEN _CONTINUE
    IF _FILEEXISTS(folder$ + new$) THEN
        PRINT old$; ": there is a "; new$; " already"
        _CONTINUE
    END IF
    PRINT old$; " -> "; new$
    IF sure THEN NAME folder$ + old$ AS folder$ + new$
    done = done + 1
NEXT
PRINT done; "of"; names.Count; "files"
IF sure = 0 AND done > 0 THEN PRINT "Nothing is renamed yet: add yes at the end."
