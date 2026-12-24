' The words that a text has most often.
'   words.bas FILE [HOW MANY]
'$IMPORT:'collections'
'$IMPORT:'ochre.system'
IF _COMMANDCOUNT = 0 THEN
    PRINT "usage: words.bas FILE [HOW MANY]"
    SYSTEM 2
END IF
many = 10
IF _COMMANDCOUNT > 1 THEN many = VAL(COMMAND$(2))

TRY
    text$ = LCASE$(System_ReadFile$(COMMAND$(1)))
CATCH e
    PRINT "Cannot read it: "; _ERRORMESSAGE$
    SYSTEM 1
END TRY

' Everything between two words becomes a space.
signs$ = ".,;:!?()[]-" + CHR$(34) + CHR$(9) + CHR$(10) + CHR$(13)
FOR i = 1 TO LEN(text$)
    IF INSTR(signs$, MID$(text$, i, 1)) THEN MID$(text$, i, 1) = " "
NEXT

' How often each one is there.
DIM words AS List, counts AS Dict
words.Split text$, " "
FOR i = 0 TO words.Count - 1
    w$ = words.Get(i)
    IF LEN(w$) THEN counts.Set w$, _TOSTR$(VAL(counts.Get(w$, "0")) + 1)
NEXT

' The largest one again and again.
FOR n = 1 TO many
    best = 0
    FOR i = 0 TO counts.Count - 1
        count = VAL(counts.Value(i))
        IF count > best THEN best = count: at = i
    NEXT
    IF best = 0 THEN EXIT FOR
    PRINT best; TAB(8); counts.Key(at)
    counts.Set counts.Key(at), "0"
NEXT
PRINT counts.Count; "different words"
