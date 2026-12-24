#!/sys/apps/basic
' The words that a text has most often.
'   words.bas FILE [HOW MANY]
IF ARGC = 0 THEN
    PRINT "usage: words.bas FILE [HOW MANY]"
    END 2
END IF
many = 10
IF ARGC > 1 THEN many = VAL(ARG$(2))

TRY
    text$ = LCASE$(READFILE$(ARG$(1)))
CATCH
    PRINT "Cannot read it: "; ERR$
    END 1
END TRY

FOR i = 1 TO LEN(SIGNS$())
    text$ = REPLACE$(text$, MID$(SIGNS$(), i, 1), " ")
NEXT
text$ = REPLACE$(REPLACE$(text$, CHR$(10), " "), CHR$(13), " ")
SPLIT text$, " ", all$()
SORT all$()

' Equal words are beside each other now.
DIM lines$(1 TO MAX(1, UBOUND(all$)))
kinds = 0
i = 1
DO WHILE i <= UBOUND(all$)
    n = 0
    word$ = all$(i)
    DO
        n += 1
        i += 1
        IF i > UBOUND(all$) THEN EXIT DO
    LOOP WHILE all$(i) = word$
    IF word$ <> "" THEN
        kinds += 1
        lines$(kinds) = FORMAT$(n, "000000") & " " & word$
    END IF
LOOP

SORT lines$()
FOR i = UBOUND(lines$) TO MAX(1, UBOUND(lines$) - many + 1) STEP -1
    IF lines$(i) <> "" THEN PRINT VAL(lines$(i)); TAB(8); MID$(lines$(i), 8)
NEXT
PRINT kinds; " different words"

FUNCTION SIGNS$()
    RETURN ".,;:!?()[]""'-"
END FUNCTION
