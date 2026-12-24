'===============================================================================
' Ochre - how its modules reach the system ('$IMPORT:'ochre.core')
'===============================================================================
' Used by ochre.dialog, ochre.system and ochre.window. The arguments of a call go
' first, one by one, then the name of the function; a mistake there ends in ERROR.
'===============================================================================

DECLARE LIBRARY
    SUB ochre_text (BYVAL at AS _OFFSET, BYVAL length AS _INTEGER64)
    SUB ochre_number (BYVAL n AS DOUBLE)
    FUNCTION ochre_run& (BYVAL at AS _OFFSET, BYVAL length AS _INTEGER64)
    FUNCTION ochre_result_len&& ()
    SUB ochre_result_copy (BYVAL dst AS _OFFSET, BYVAL room AS _INTEGER64)
    FUNCTION ochre_value# ()
END DECLARE

SUB Ochre_PassText (value AS STRING)
    ochre_text _OFFSET(value), LEN(value)
END SUB

' Runs a function and gives its number.
FUNCTION Ochre_Call# (what AS STRING)
    DIM problem AS LONG
    problem = ochre_run&(_OFFSET(what), LEN(what))
    IF problem THEN ERROR problem
    Ochre_Call# = ochre_value#
END FUNCTION

' Runs a function and gives its text.
FUNCTION Ochre_CallText$ (what AS STRING)
    DIM n AS _INTEGER64, buffer AS STRING, ignored AS DOUBLE
    ignored = Ochre_Call#(what)
    n = ochre_result_len&&
    IF n <= 0 THEN EXIT FUNCTION
    buffer = SPACE$(n)
    ochre_result_copy _OFFSET(buffer), n
    Ochre_CallText$ = buffer
END FUNCTION

' Runs a function that gives nothing.
SUB Ochre_Do (what AS STRING)
    DIM ignored AS DOUBLE
    ignored = Ochre_Call#(what)
END SUB
