       IDENTIFICATION DIVISION.
       PROGRAM-ID. GOTOTHRU.
      * A PERFORM returns only at the end of the paragraph it performed
      * (or of its THRU paragraph): a GO TO out of it falls through the
      * paragraphs after the one it went to (issue 28).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 I PIC 99 VALUE 0.
       01 S PIC 99 VALUE 0.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM SUM-LOOP THRU SUM-EXIT.
           DISPLAY "SUM " S.
           PERFORM A1 THRU A3.
           PERFORM A2.
           CALL "SUBP".
           PERFORM JUMPER.
           DISPLAY "NOT REACHED".
           STOP RUN.
       SUM-LOOP.
           ADD 1 TO I.
           IF I > 4 GO TO SUM-EXIT.
           ADD I TO S.
           GO TO SUM-LOOP.
       SUM-EXIT.
           EXIT.
       A1.
           DISPLAY "A1".
       A2.
           DISPLAY "A2".
       A3.
           DISPLAY "A3".
       JUMPER.
           DISPLAY "JUMPER".
           GO TO B1.
       B0.
           DISPLAY "NOT REACHED".
       B1.
           DISPLAY "B1".
       B2.
           DISPLAY "B2, then the run ends".
       END PROGRAM GOTOTHRU.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. SUBP.
       PROCEDURE DIVISION.
       S1.
           DISPLAY "SUBP S1".
       S2.
           DISPLAY "SUBP S2".
           GOBACK.
       END PROGRAM SUBP.
