#!/sys/apps/basic
' A game: find the number.
number = INT(RND * 100) + 1
tries = 0
PRINT "I think of a number from 1 to 100."
DO
    INPUT "Your guess"; guess
    tries += 1
    SELECT CASE guess
        CASE IS < number: PRINT "It is larger."
        CASE IS > number: PRINT "It is smaller."
    END SELECT
LOOP UNTIL guess = number
PRINT "Yes! You needed "; tries; " tries."
SELECT CASE tries
    CASE 1 TO 5: PRINT "That was very good."
    CASE 6, 7: PRINT "That was good."
    CASE ELSE: PRINT "Hint: always ask for the middle."
END SELECT
