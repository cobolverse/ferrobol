       IDENTIFICATION DIVISION.
       PROGRAM-ID. SELFLOOP.
      * Paragraphs that PERFORM themselves as their last statement
      * (issue 29: the native back end failed to build them).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9(2) VALUE 0.
       PROCEDURE DIVISION.
       A-PARA.
           PERFORM B-PARA.
           DISPLAY "BACK " N.
           PERFORM C-PARA.
           STOP RUN.
       B-PARA.
           ADD 1 TO N.
           IF N < 3
               PERFORM B-PARA
           END-IF.
           DISPLAY N.
       C-PARA.
           ADD 1 TO N.
           DISPLAY "C " N.
           IF N > 5 STOP RUN END-IF.
           PERFORM C-PARA.
