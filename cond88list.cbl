       IDENTIFICATION DIVISION.
       PROGRAM-ID. COND88LIST.
      * An 88 with several VALUEs (issue 6): true when the item holds any.
      * WHEN a AND b under EVALUATE TRUE needs both.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 C PIC X VALUE "M".
          88 C-OK VALUES "Y" "M".
       01 N PIC 99 VALUE 7.
          88 N-ODD VALUES 1 3 5 7 9.
          88 N-MID VALUES 4 THRU 6 10 THRU 12.
       PROCEDURE DIVISION.
           IF C-OK DISPLAY "C OK" ELSE DISPLAY "C NOT OK".
           MOVE "X" TO C.
           IF NOT C-OK DISPLAY "X NOT OK".
           SET C-OK TO TRUE.
           DISPLAY "SET " C.
           PERFORM VARYING N FROM 3 BY 3 UNTIL N > 12
               EVALUATE TRUE
                   WHEN N-ODD DISPLAY N " ODD"
                   WHEN N-MID DISPLAY N " MID"
                   WHEN OTHER DISPLAY N " OTHER"
               END-EVALUATE
           END-PERFORM.
           MOVE 7 TO N.
           EVALUATE TRUE
               WHEN N > 1 AND N < 5 DISPLAY "IN"
               WHEN N-ODD AND NOT C-OK DISPLAY "ODD, NOT OK"
               WHEN N-ODD AND C-OK DISPLAY "ODD AND OK"
               WHEN OTHER DISPLAY "OUT"
           END-EVALUATE.
           STOP RUN.
