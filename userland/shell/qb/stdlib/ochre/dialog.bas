'===============================================================================
' Ochre - small windows with a question ('$IMPORT:'ochre.dialog')
'===============================================================================
' A text of many lines is separated with CHR$(10). After each of them, but the first,
' Dialog_Cancelled& tells whether there was an answer. docs/BASIC.md has them all.
'
'   who$ = Dialog_Input$("What is your name?", "Hello")
'   IF Dialog_Cancelled& = 0 THEN Dialog_Message "Hello " + who$
'===============================================================================

'$IMPORT:'ochre.core'

' A text and an OK button.
SUB Dialog_Message (message AS STRING, OPTIONAL title AS STRING = "")
    Ochre_PassText message
    Ochre_PassText title
    Ochre_Do "dialog.message"
END SUB

' Yes and No; -1 for yes.
FUNCTION Dialog_Ask& (question AS STRING, OPTIONAL title AS STRING = "")
    Ochre_PassText question
    Ochre_PassText title
    Dialog_Ask& = Ochre_Call#("dialog.ask")
END FUNCTION

' A line of text; usual is there already.
FUNCTION Dialog_Input$ (question AS STRING, OPTIONAL title AS STRING = "", OPTIONAL usual AS STRING = "")
    Ochre_PassText question
    Ochre_PassText title
    Ochre_PassText usual
    Dialog_Input$ = Ochre_CallText$("dialog.input")
END FUNCTION

' The user picks a file. kinds as "png jpg", empty for every file.
FUNCTION Dialog_OpenFile$ (title AS STRING, OPTIONAL kinds AS STRING = "", OPTIONAL folder AS STRING = "")
    Ochre_PassText title
    Ochre_PassText kinds
    Ochre_PassText folder
    Dialog_OpenFile$ = Ochre_CallText$("dialog.open")
END FUNCTION

' The user picks where to save.
FUNCTION Dialog_SaveFile$ (title AS STRING, OPTIONAL fileName AS STRING = "", OPTIONAL folder AS STRING = "")
    Ochre_PassText title
    Ochre_PassText fileName
    Ochre_PassText folder
    Dialog_SaveFile$ = Ochre_CallText$("dialog.save")
END FUNCTION

' The user picks a folder.
FUNCTION Dialog_Folder$ (title AS STRING, OPTIONAL folder AS STRING = "")
    Ochre_PassText title
    Ochre_PassText folder
    Dialog_Folder$ = Ochre_CallText$("dialog.folder")
END FUNCTION

' -1 if the last dialog was closed without an answer.
FUNCTION Dialog_Cancelled& ()
    Dialog_Cancelled& = Ochre_Call#("dialog.cancelled")
END FUNCTION
