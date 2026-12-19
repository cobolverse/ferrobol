       IDENTIFICATION DIVISION.
       PROGRAM-ID. RETCODE.
      * RETURN-CODE needs no declaration, and its value is the exit
      * status (ferrobol#6). retcode.rc holds the expected status.
       PROCEDURE DIVISION.
           DISPLAY "RC " RETURN-CODE
           MOVE 3 TO RETURN-CODE
           ADD 4 TO RETURN-CODE
           DISPLAY "RC " RETURN-CODE
           STOP RUN.
