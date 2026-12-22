       IDENTIFICATION DIVISION.
       PROGRAM-ID. DEEPCALL.
      * A paragraph that performs itself: 100 deep returns, and without
      * end is a run-time error, not a crash.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9(6) VALUE 0.
       PROCEDURE DIVISION.
       A-PARA.
           DISPLAY "START".
           PERFORM B-PARA.
           DISPLAY "N " N.
           MOVE 0 TO N.
           PERFORM C-PARA.
           STOP RUN.
       B-PARA.
           ADD 1 TO N.
           IF N < 100 PERFORM B-PARA END-IF.
       C-PARA.
           ADD 1 TO N.
           PERFORM C-PARA.
