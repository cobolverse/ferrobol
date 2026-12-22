       IDENTIFICATION DIVISION.
       PROGRAM-ID. GOTOOUT.
      * GO TOs out of performed paragraphs: into a paragraph that is
      * performed too, back into the first, and into itself.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 M PIC 9(4) VALUE 0.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM P1.
           PERFORM P1 3 TIMES.
           PERFORM P2.
           PERFORM P3.
           DISPLAY "M " M.
           STOP RUN.
       P1.
           ADD 1 TO M.
           IF M = 2 GO TO P2 END-IF.
           DISPLAY "P1 " M.
       P2.
           DISPLAY "P2 " M.
           IF M = 3 GO TO P1 END-IF.
       P3.
           ADD 1 TO M.
           IF M < 9 GO TO P3 END-IF.
           GO TO P4.
       P4.
           DISPLAY "P4 " M.
